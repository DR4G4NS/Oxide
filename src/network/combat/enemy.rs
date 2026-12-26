//! Enemy AI / wave spawn / base handling. The collision leaf lookups and
//! support/effect helpers live here with their consumers; the listener
//! adapter re-exports them through crate::network::listener::*.

use crate::network::buildings::power as power_nodes;
use dashmap::DashMap;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use crate::network::buildings::snapshot::dynamic_tile_health;

use tracing::{info, warn};

use crate::network::buildings::placement as building_placement;
use crate::network::economy::*;
use crate::network::units::*;
use crate::network::world::*;

use crate::network::combat::damage::apply_unit_armor;
use crate::network::combat::unit_combat::invalidate_navigation_for_block;
use crate::network::units::mining::heal_building_for_team;
use crate::network::wire::encode_build_health_update_frame;

pub(crate) fn hostile_unit_count(world: &DynamicWorld) -> u32 {
    let wave_team = world.wave_rules.read().wave_team;
    world
        .enemies
        .iter()
        .filter(|unit| {
            unit.team == wave_team && crate::game::unit_types::unit_type_is_enemy(unit.unit_type)
        })
        .count()
        .try_into()
        .unwrap_or(u32::MAX)
}

pub(crate) fn nearest_player_building(
    world: &DynamicWorld,
    x: f32,
    y: f32,
) -> Option<(i32, f32, f32)> {
    let dynamic = world
        .tiles
        .iter()
        .filter(|tile| tile.block != 0 && tile.team == 1)
        .map(|tile| {
            let target_x = (tile.position >> 16) as i16 as f32 * 8.0;
            let target_y = tile.position as i16 as f32 * 8.0;
            (
                (target_x - x).hypot(target_y - y),
                tile.position,
                target_x,
                target_y,
            )
        });
    let base = world
        .base_buildings
        .iter()
        .filter(|building| building.team == 1)
        .map(|building| {
            let target_x = (building.position >> 16) as i16 as f32 * 8.0;
            let target_y = building.position as i16 as f32 * 8.0;
            (
                (target_x - x).hypot(target_y - y),
                building.position,
                target_x,
                target_y,
            )
        });
    dynamic
        .chain(base)
        .min_by(|left, right| left.0.total_cmp(&right.0))
        .map(|(_, position, target_x, target_y)| (position, target_x, target_y))
}

fn packed_tile(tx: i32, ty: i32) -> i32 {
    (tx << 16) | (ty & 0xFFFF)
}

/// Floor content id under a world position (0 when out of bounds).
/// Uses official `World.toTile` (ASTRA E04), not `floor(x/8)`.
pub(crate) fn floor_at(world: &DynamicWorld, x: f32, y: f32) -> i16 {
    floor_at_tile(world, world_to_tile(x), world_to_tile(y))
}

pub(crate) fn floor_at_tile(world: &DynamicWorld, tx: i32, ty: i32) -> i16 {
    if tx < 0 || ty < 0 || tx >= world.width || ty >= world.height {
        return 0;
    }
    if let Some(over) = world
        .game_state
        .extras
        .floor_overrides
        .get(&packed_tile(tx, ty))
    {
        return *over;
    }
    let idx = (ty * world.width + tx) as usize;
    world.floors.get(idx).copied().unwrap_or(0)
}

/// Overlay (ore) content id under a world position.
/// Uses official `World.toTile` (ASTRA E04), not `floor(x/8)`.
pub(crate) fn overlay_at(world: &DynamicWorld, x: f32, y: f32) -> i16 {
    overlay_at_tile(world, world_to_tile(x), world_to_tile(y))
}

pub(crate) fn overlay_at_tile(world: &DynamicWorld, tx: i32, ty: i32) -> i16 {
    if tx < 0 || ty < 0 || tx >= world.width || ty >= world.height {
        return 0;
    }
    if let Some(over) = world
        .game_state
        .extras
        .overlay_overrides
        .get(&packed_tile(tx, ty))
    {
        return *over;
    }
    let idx = (ty * world.width + tx) as usize;
    world.overlays.get(idx).copied().unwrap_or(0)
}

pub(crate) fn navigation_index(world: &DynamicWorld, x: i32, y: i32) -> Option<usize> {
    (x >= 0 && y >= 0 && x < world.width && y < world.height)
        .then_some((y * world.width + x) as usize)
}

/// Official `World.toTile`: `Math.round(coord / tilesize)` via `floor(x+0.5)`.
pub(crate) fn world_to_tile(coord: f32) -> i32 {
    (coord / 8.0 + 0.5).floor() as i32
}

pub(crate) fn world_to_tile_in_map(coord: f32, extent: i32) -> i32 {
    world_to_tile(coord).clamp(0, extent.saturating_sub(1))
}

/// Pathfinder cost-field variants. Ground uses `costGround` (ASTRA E04):
/// only `allDeep` liquid is a wall; shallow water is costly. Naval prefers
/// liquid and pays a high cost on land rather than treating every land tile
/// as equally impassable when a channel exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NavigationClass {
    Ground,
    Legs,
    Naval,
    Hover,
}

impl NavigationClass {
    pub(crate) fn for_control(id: i16) -> Self {
        match crate::game::unit_types::unit_stats(id).map(|v| v.control_path_type) {
            Some(1) => Self::Hover,
            Some(2) => Self::Legs,
            Some(3) => Self::Naval,
            _ => Self::Ground,
        }
    }

    pub(crate) fn for_unit(id: i16) -> Self {
        match crate::game::unit_types::unit_stats(id).map(|v| v.flowfield_path_type) {
            Some(1) => Self::Legs,
            Some(2) => Self::Naval,
            Some(5) => Self::Hover,
            _ => Self::Ground,
        }
    }
}

pub(crate) fn navigation_field_class(
    world: &DynamicWorld,
    class: NavigationClass,
) -> Arc<NavigationGrid> {
    let revision = world.navigation_revision.load(Ordering::Relaxed);
    let cache = match class {
        NavigationClass::Ground => &world.ground_navigation,
        NavigationClass::Legs => &world.leg_navigation,
        NavigationClass::Naval => &world.naval_navigation,
        NavigationClass::Hover => &world.hover_navigation,
    };
    let mut cached = cache.lock();
    if let Some(field) = cached.as_ref().filter(|field| field.revision == revision) {
        return field.costs.clone();
    }
    let mut grid = build_navigation_field_class(world, class);
    if cached.is_some() {
        grid.refresh_targets();
    }
    let costs = Arc::new(grid);
    *cached = Some(NavigationField {
        revision,
        costs: costs.clone(),
    });
    costs
}

/// A bounded cache owned by one world; revisions are local to that world.
#[derive(Default)]
pub(crate) struct TowardNavigationCache {
    revision: u64,
    dimensions: (i32, i32),
    fields: Vec<TowardNavigationEntry>,
    controls: Vec<(NavigationClass, u8, Arc<ControlCosts>)>,
}

impl TowardNavigationCache {
    fn observe(&mut self, world: &DynamicWorld) {
        let revision = world.navigation_revision.load(Ordering::Relaxed);
        if self.revision != revision || self.dimensions != (world.width, world.height) {
            self.fields.clear();
            self.controls.clear();
            self.revision = revision;
            self.dimensions = (world.width, world.height);
        }
    }
}

/// CommandAI and LogicAI share a terrain cost grid per movement class and team.
/// The individual order is deliberately absent from the key.
pub(crate) struct ControlCosts {
    pub terrain: Vec<u32>,
    pub dangerous: Vec<bool>,
    pub water: Vec<bool>,
}

pub(crate) fn build_control_costs(
    world: &DynamicWorld,
    class: NavigationClass,
    team: u8,
) -> ControlCosts {
    let cells = navigation_cells(world);
    ControlCosts {
        terrain: (0..cells.len())
            .map(|i| path_cell_cost(world, &cells, i, class, team, true))
            .collect(),
        dangerous: cells.iter().map(|c| c.dangerous).collect(),
        water: cells.iter().map(|c| !c.ground && !c.solid).collect(),
    }
}

pub(crate) fn control_costs(
    world: &DynamicWorld,
    class: NavigationClass,
    team: u8,
) -> Arc<ControlCosts> {
    let mut cache = world.toward_navigation.lock();
    cache.observe(world);
    if let Some((_, _, costs)) = cache
        .controls
        .iter()
        .find(|(kind, owner, _)| *owner == team && *kind == class)
    {
        return costs.clone();
    }
    let costs = Arc::new(build_control_costs(world, class, team));
    if cache.controls.len() >= 8 {
        cache.controls.remove(0);
    }
    cache.controls.push((class, team, costs.clone()));
    costs
}

struct TowardNavigationEntry {
    class: NavigationClass,
    team: u8,
    goal: (i32, i32),
    refresh: Option<std::time::Instant>,
    costs: Arc<NavigationGrid>,
}

/// Pathfinder `PositionTarget` field toward an arbitrary tile.
pub(crate) fn navigation_field_toward(
    world: &DynamicWorld,
    class: NavigationClass,
    goal_x: i32,
    goal_y: i32,
    agent_team: u8,
) -> Arc<NavigationGrid> {
    let mut cache = world.toward_navigation.lock();
    cache.observe(world);
    if let Some(entry) = cache.fields.iter_mut().find(|entry| {
        entry.class == class && entry.team == agent_team && entry.goal == (goal_x, goal_y)
    }) {
        if entry
            .refresh
            .is_some_and(|start| start.elapsed() >= std::time::Duration::from_millis(900))
        {
            Arc::make_mut(&mut entry.costs).refresh_targets();
            entry.refresh = None;
        }
        return entry.costs.clone();
    }
    let costs = Arc::new(build_navigation_field_toward(
        world, class, goal_x, goal_y, agent_team,
    ));
    if cache.fields.len() >= 16 {
        cache.fields.remove(0);
    }
    cache.fields.push(TowardNavigationEntry {
        class,
        team: agent_team,
        goal: (goal_x, goal_y),
        refresh: Some(std::time::Instant::now()),
        costs: costs.clone(),
    });
    costs
}

pub(crate) fn tile_is_leg_solid(block: i16, floor: i16, data: u8) -> bool {
    let block_navigation = crate::game::content::block_navigation(block);
    let pathing = crate::game::content::block_pathing(block);
    let natural_filled_wall =
        block_navigation.solid && !pathing.synthetic && pathing.fills_tile && (data as i8) >= 2;
    let solid_floor_without_wall =
        crate::game::content::block_navigation(floor).solid && block == 0;
    natural_filled_wall || solid_floor_without_wall
}

/// A Pathfinder field has separate entry tests and propagation costs. In
/// particular a naval path may propagate across land without steering onto it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NavigationGrid {
    weights: Vec<u32>,
    pub(crate) passable: Vec<bool>,
    pub(crate) dangerous: Vec<bool>,
    goals: Vec<usize>,
}

impl std::ops::Deref for NavigationGrid {
    type Target = [u32];

    fn deref(&self) -> &Self::Target {
        &self.weights
    }
}

impl NavigationGrid {
    pub(crate) fn refresh_targets(&mut self) {
        for target in &self.goals {
            self.weights[*target] = 0;
        }
    }
}

#[derive(Clone, Copy, Default)]
struct PathCell {
    solid: bool,
    wall: bool,
    deep: bool,
    dangerous: bool,
    damaging: bool,
    liquid: bool,
    ground: bool,
    legs_blocked: bool,
    team_passable: bool,
    team: u8,
    health: u8,
}

const NO_PATH: u32 = u32::MAX / 4;

/// Snapshot positions before looking up neighbours. No map guards are kept
/// during field expansion, and every terrain property is evaluated once.
fn navigation_cells(world: &DynamicWorld) -> Vec<PathCell> {
    use crate::game::content::{block_navigation, building_check_solid};
    let total = (world.width * world.height).max(0) as usize;
    let mut buildings = vec![None; total];
    let mut apply = |position: i32, block: i16, team: u8, health: f32, door_open: bool| {
        if let Some(i) = navigation_index(world, position >> 16, i32::from(position as i16)) {
            buildings[i] = Some((block, team, health, door_open));
        }
    };
    for building in world.base_buildings.iter() {
        for &pos in std::iter::once(&building.position).chain(&building.occupied) {
            apply(pos, building.block, building.team, building.health, false);
        }
    }
    for tile in world.tiles.iter() {
        let health = dynamic_tile_health(&tile);
        for &pos in std::iter::once(&tile.position).chain(&tile.occupied) {
            apply(pos, tile.block, tile.team, health, tile.door_open);
        }
    }
    let core_capture = world.wave_rules.read().core_capture;
    let floors_changed = !world.game_state.extras.floor_overrides.is_empty();
    buildings
        .into_iter()
        .enumerate()
        .map(|(i, building)| {
            let floor_id = if floors_changed {
                floor_at_tile(world, i as i32 % world.width, i as i32 / world.width)
            } else {
                world.floors.get(i).copied().unwrap_or(0)
            };
            let (block, owner, hp, open) = building.unwrap_or_else(|| {
                (
                    world.base_blocks.get(i).copied().unwrap_or(0),
                    0,
                    0.0,
                    false,
                )
            });
            let floor = block_navigation(floor_id);
            let nav = block_navigation(block);
            let solid = floor.solid || nav.solid || building_check_solid(block, open);
            PathCell {
                solid,
                wall: solid && !nav.team_passable,
                team_passable: nav.team_passable,
                team: if core_capture && owner == 0 && building.is_some() && block != 0 {
                    255
                } else {
                    owner
                },
                health: if solid && !matches!(block, 339..=344) && block != 0 {
                    ((hp / 40.0) as u8).min(80)
                } else {
                    0
                },
                deep: block == 0 && floor.deep,
                dangerous: !nav.solid && (floor.deep || floor.damages),
                damaging: floor.damages,
                liquid: floor.liquid
                    && match world.game_state.simulation_version {
                        crate::compat_target::SimulationVersion::Current => !nav.solid,
                        crate::compat_target::SimulationVersion::Previous => block == 0,
                    },
                ground: !floor.liquid,
                legs_blocked: tile_is_leg_solid(
                    block,
                    floor_id,
                    world.tile_data.get(i).copied().unwrap_or(0),
                ),
            }
        })
        .collect()
}

fn path_cell_cost(
    world: &DynamicWorld,
    cells: &[PathCell],
    index: usize,
    class: NavigationClass,
    team: u8,
    controlled: bool,
) -> u32 {
    let cell = cells[index];
    if !controlled && class == NavigationClass::Legs {
        return if cell.legs_blocked {
            NO_PATH
        } else {
            1 + u32::from(cell.deep) * 6000 + u32::from(cell.solid) * 5
        };
    }
    let x = index as i32 % world.width;
    let y = index as i32 / world.width;
    let mut near_solid = false;
    let mut near_water = false;
    let mut near_ground = false;
    let mut near_deep = cell.deep;
    let mut near_leg_solid = false;
    let mut surrounded = cell.deep;
    for (dx, dy) in [(1, 0), (0, 1), (-1, 0), (0, -1)] {
        if let Some(i) = navigation_index(world, x + dx, y + dy) {
            let other = cells[i];
            near_solid |= other.wall;
            near_water |= other.liquid && other.deep;
            near_ground |= other.ground;
            near_deep |= other.deep;
            near_leg_solid |= other.legs_blocked;
            surrounded &= other.deep;
        }
    }
    if class == NavigationClass::Legs {
        return if cell.legs_blocked {
            NO_PATH
        } else {
            1 + u32::from(near_deep) * 8
                + u32::from(cell.deep) * 6000
                + u32::from(near_leg_solid) * 3
        };
    }
    let health_cost = u32::from(cell.health) * 5;
    if !controlled && class == NavigationClass::Naval {
        let land = !cell.liquid || cell.solid && (cell.team == team || cell.team == 0);
        let base = if land { 7000 } else { 1 + health_cost };
        return base
            + u32::from(near_solid || near_ground) * 14
            + u32::from(!cell.deep)
            + u32::from(cell.damaging) * 35;
    }
    if cell.solid && (cell.team == 0 || (cell.team == team && !cell.team_passable)) {
        return NO_PATH;
    }
    let enemy_wall = u32::from(cell.solid && cell.team != team && cell.team != 0) * 1_000_000;
    if class == NavigationClass::Naval {
        return (if cell.liquid { 1 } else { 6000 })
            + enemy_wall
            + u32::from(near_solid || near_ground) * 6;
    }
    let base = if controlled {
        1 + enemy_wall + u32::from(near_solid) * 6
    } else {
        1 + health_cost + u32::from(near_solid) * 2
    };
    if class == NavigationClass::Hover {
        return base;
    }
    if surrounded
        && [(1, 1), (-1, 1), (-1, -1), (1, -1)]
            .into_iter()
            .all(|(dx, dy)| navigation_index(world, x + dx, y + dy).is_none_or(|i| cells[i].deep))
    {
        return NO_PATH;
    }
    base + u32::from(near_water) * if controlled { 8 } else { 6 }
        + u32::from(cell.deep) * 6000
        + u32::from(cell.damaging) * if controlled { 50 } else { 30 }
}

pub(crate) fn build_navigation_field_class(
    world: &DynamicWorld,
    class: NavigationClass,
) -> NavigationGrid {
    let wave_team = world.wave_rules.read().wave_team;
    let mut goals = registered_core_teams(world)
        .into_iter()
        .filter(|id| *id != wave_team && *id != 0)
        .flat_map(|team| team_core_snapshot(world, team))
        .filter(|core| core.health > 0.0)
        .filter_map(|core| {
            navigation_index(world, core.position >> 16, i32::from(core.position as i16))
        })
        .collect::<Vec<_>>();
    if goals.is_empty() {
        let (x, y) = core_tile(world);
        goals.extend(navigation_index(world, i32::from(x), i32::from(y)));
    }
    build_navigation_grid(world, class, goals, wave_team)
}

pub(crate) fn build_navigation_field_toward(
    world: &DynamicWorld,
    class: NavigationClass,
    goal_x: i32,
    goal_y: i32,
    agent_team: u8,
) -> NavigationGrid {
    let goals = navigation_index(world, goal_x, goal_y)
        .into_iter()
        .collect();
    build_navigation_grid(world, class, goals, agent_team)
}

fn build_navigation_grid(
    world: &DynamicWorld,
    class: NavigationClass,
    goals: Vec<usize>,
    agent_team: u8,
) -> NavigationGrid {
    let cells = navigation_cells(world);
    let travel: Vec<_> = (0..cells.len())
        .map(|i| path_cell_cost(world, &cells, i, class, agent_team, false))
        .collect();
    let passable = travel
        .iter()
        .map(|step| *step < NO_PATH && (class != NavigationClass::Naval || *step < 6000))
        .collect();
    let dangerous = cells
        .iter()
        .map(|cell| class == NavigationClass::Ground && cell.dangerous)
        .collect();
    let mut weights = vec![NO_PATH; cells.len()];
    let mut pending = BinaryHeap::new();
    for &target in &goals {
        weights[target] = 0;
        pending.push((Reverse(0u32), target));
    }
    while let Some((Reverse(cost), index)) = pending.pop() {
        if cost != weights[index] {
            continue;
        }
        let x = index as i32 % world.width;
        let y = index as i32 / world.width;
        for (dx, dy) in [(1, 0), (0, 1), (-1, 0), (0, -1)] {
            if let Some(next) = navigation_index(world, x + dx, y + dy) {
                let candidate = cost.saturating_add(travel[next]);
                if candidate < weights[next] {
                    weights[next] = candidate;
                    pending.push((Reverse(candidate), next));
                }
            }
        }
    }
    // Initial Java registerPath seeds each goal at zero but does not stamp
    // its search ID. The first reachable neighbour can visit it once.
    // updateTargets marks goals as visited on subsequent searches.
    for &target in &goals {
        if travel[target] == NO_PATH {
            continue;
        }
        let x = target as i32 % world.width;
        let y = target as i32 / world.width;
        if let Some(best) = [(1, 0), (0, 1), (-1, 0), (0, -1)]
            .into_iter()
            .filter_map(|(dx, dy)| navigation_index(world, x + dx, y + dy))
            .map(|n| weights[n])
            .filter(|cost| *cost < NO_PATH)
            .min()
        {
            weights[target] = best.saturating_add(travel[target]).min(NO_PATH);
        }
    }
    NavigationGrid {
        weights,
        passable,
        dangerous,
        goals,
    }
}

pub(crate) fn base_building_at(world: &DynamicWorld, position: i32) -> Option<BaseBuildingState> {
    world
        .base_buildings
        .iter()
        .find(|building| building.position == position || building.occupied.contains(&position))
        .map(|building| building.value().clone())
}

/// Returns true when the hit destroyed and removed the building.
/// After a team's registered core is destroyed, promote the next surviving
/// core of the same team (official `TeamData.cores()` rebuilds from the
/// world). If none survive, the team is left coreless: `damage_team_core`
/// already emitted the game-over for the destroyed core, and `core_health`
/// stays 0 for the team-1 mirror.
pub(crate) fn reregister_team_core(world: &DynamicWorld, team: u8) {
    let existing = crate::network::world::team_core_snapshot(world, team);
    for core in existing {
        if world
            .tiles
            .get(&core.position)
            .is_none_or(|tile| !(339..=344).contains(&tile.block))
        {
            crate::network::world::unregister_team_core(world, team, core.position);
        }
    }
    let positions: Vec<_> = world
        .tiles
        .iter()
        .filter_map(|tile| {
            (tile.team == team && (339..=344).contains(&tile.block)).then(|| {
                let max = crate::game::content::block_health(tile.block);
                TeamCore {
                    position: tile.position,
                    block: tile.block,
                    health: tile.health.min(max),
                    max_health: max,
                }
            })
        })
        .collect();
    for core in positions {
        crate::network::world::register_team_core(world, team, core);
    }
}

/// RtsAI.damagedSet (BuildDamageEvent listener): remember that `position`
/// took damage this tick so squads can pick defend targets for the next
/// ~two assignSquads windows (120-tick cadence each).
pub(crate) fn record_damaged_building(world: &DynamicWorld, position: i32) {
    let tick = world
        .game_state
        .world_ticks
        .load(std::sync::atomic::Ordering::Relaxed);
    let mut window = world.damaged_window.lock();
    window.retain(|(pos, seen)| *pos != position && tick.saturating_sub(*seen) < 240);
    window.push((position, tick));
}

/// Whether `position` was damaged within the current defend window.
pub(crate) fn recently_damaged(world: &DynamicWorld, position: i32) -> bool {
    let tick = world
        .game_state
        .world_ticks
        .load(std::sync::atomic::Ordering::Relaxed);
    world
        .damaged_window
        .lock()
        .iter()
        .any(|(pos, seen)| *pos == position && tick.saturating_sub(*seen) <= 240)
}

/// Phase walls 224/225: `chanceDeflect = 10` → P(deflect) = min(1, 10/damage).
fn wall_deflects(world: &DynamicWorld, position: i32, block: i16, damage: f32) -> bool {
    if !matches!(block, 224 | 225) {
        return false;
    }
    let chance = (10.0 / damage.max(1.0)).min(1.0);
    let tick = *world.game_state.simulation_time.read() as i64;
    let mut rand = crate::engine::arc_rand::ArcRand::new((i64::from(position) << 16) ^ tick);
    rand.next_float() < chance
}

/// Surge walls 226/227: `lightningChance = 0.05`, 20 damage, length 17 tiles.
fn wall_surge_lightning(world: &DynamicWorld, position: i32, block: i16, team: u8) {
    if !matches!(block, 226 | 227) {
        return;
    }
    let tick = *world.game_state.simulation_time.read() as i64;
    let mut rand =
        crate::engine::arc_rand::ArcRand::new((i64::from(position) << 16) ^ tick ^ 0x5A17);
    if rand.next_float() >= 0.05 {
        return;
    }
    let wx = (position >> 16) as i16 as f32 * 8.0;
    let wy = position as i16 as f32 * 8.0;
    world.game_state.extras.queue_wall_lightning(wx, wy, team);
}

pub(crate) fn damage_building(
    world: &DynamicWorld,
    position: i32,
    damage: f32,
) -> Option<(bool, f32)> {
    // RtsAI.damagedSet: BuildDamageEvent feeds the squad defend window.
    record_damaged_building(world, position);
    // BuildingComp.lastDamageTime: feeds RepairBeamWeapon's
    // wasRecentlyDamaged heal modifier.
    world
        .building_last_damage
        .insert(position, *world.game_state.simulation_time.read());
    if let Some(tile) = world.tiles.get(&position) {
        if wall_deflects(world, position, tile.block, damage) {
            return Some((false, tile.health));
        }
    }
    if let Some(mut tile) = world.tiles.get_mut(&position) {
        let max_health = crate::game::content::block_health(tile.block);
        if tile.health <= 0.0 || tile.health > max_health {
            tile.health = max_health;
        }
        // BulletType.damageMultiplier already applied the shooter's rule at
        // creation. Only the victim's blockHealth divides incoming damage.
        let building_team = tile.team;
        let rules = world.wave_rules.read();
        let team_rule = rules.team_rule(building_team);
        let health_mult = rules.block_health_multiplier * team_rule.block_health_multiplier;
        let effective = if health_mult.abs() <= 0.0001 {
            tile.health + 1.0
        } else {
            damage / health_mult
        };
        tile.health -= apply_unit_armor(effective, crate::game::content::block_armor(tile.block));
        let destroyed = tile.health <= 0.0;
        let health = tile.health.max(0.0);
        let block = tile.block;
        let destroyed_state = destroyed.then(|| tile.clone());
        drop(tile);
        wall_surge_lightning(world, position, block, building_team);
        if let Some(building) = destroyed_state {
            building_placement::teardown_building_in_place(world, position);
            world
                .tiles
                .insert(position, dynamic_building_tombstone(&building));
            // A destroyed core must be re-registered: if another core of the
            // same team survives, it becomes the team's core; otherwise the
            // team is left coreless (game-over path via damage_team_core).
            if matches!(building.block, 339..=344) {
                crate::network::world::unregister_team_core(world, building.team, position);
                reregister_team_core(world, building.team);
            }
            crate::network::core_inventory::clamp_core_inventories(world);
        }
        return Some((destroyed, health));
    }
    if let Some(building) = world.base_buildings.get(&position) {
        if wall_deflects(world, position, building.block, damage) {
            return Some((false, building.health));
        }
    }
    let mut building = world.base_buildings.get_mut(&position)?;
    let building_team = building.team;
    let rules = world.wave_rules.read();
    let team_rule = rules.team_rule(building_team);
    let health_mult = rules.block_health_multiplier * team_rule.block_health_multiplier;
    let effective = if health_mult.abs() <= 0.0001 {
        building.health + 1.0
    } else {
        damage / health_mult
    };
    building.health -=
        apply_unit_armor(effective, crate::game::content::block_armor(building.block));
    let destroyed = building.health <= 0.0;
    let health = building.health.max(0.0);
    let destroyed_state = destroyed.then(|| building.clone());
    drop(building);
    if let Some(building) = destroyed_state {
        world.base_buildings.remove(&position);
        world.weapon_aims.remove(&(true, position));
        world
            .tiles
            .insert(position, base_building_tombstone(&building));
        invalidate_navigation_for_block(world, building.block);
        crate::network::core_inventory::clamp_core_inventories(world);
        power_nodes::relink_after_insulated_removed(
            world,
            building.position,
            building.block,
            &building.occupied,
        );
    }
    Some((destroyed, health))
}

pub(crate) fn base_building_tombstone(building: &BaseBuildingState) -> DynamicTile {
    DynamicTile {
        logic_control: None,
        payload_inventory: Vec::new(),
        position: building.position,
        block: 0,
        rotation: 0,
        team: building.team,
        config: vec![0],
        enabled: true,
        message: None,
        occupied: building.occupied.clone(),
        stored_item: -1,
        stored_amount: i32::from(building.block) + 1,
        production_progress: 0.0,
        transport_progress: 0.0,
        ammo_units: 0.0,
        inventory: Vec::new(),
        power_stored: 0.0,
        power_links: Vec::new(),
        liquid_inventory: Vec::new(),
        stored_liquid: -1,
        liquid_amount: 0.0,
        output_liquid_amount: 0.0,
        junction_items: Vec::new(),
        mass_driver_incoming: Vec::new(),
        mass_driver_rotation: 90.0,
        mass_driver_waiting: Vec::new(),
        payload: None,
        payload_progress: 0.0,
        payload_rotation: 0.0,
        payload_accum: Vec::new(),
        health: 0.0,
        door_open: false,
        shield: 0.0,
        light_color: -1_900_545,
        memory: Vec::new(),
        duct_rec_dir: 0,
        unloader_offset: 0,
        conveyor_items: Vec::new(),
        factory_command: None,
        stack_state: 0,
        stack_link: -1,
        stack_cooldown: 0.0,
        generation: 0,
    }
}

pub(crate) fn dynamic_building_tombstone(building: &DynamicTile) -> DynamicTile {
    DynamicTile {
        logic_control: None,
        payload_inventory: Vec::new(),
        position: building.position,
        block: 0,
        rotation: building.rotation,
        team: building.team,
        config: building.config.clone(),
        enabled: true,
        message: None,
        occupied: building.occupied.clone(),
        stored_item: -1,
        stored_amount: i32::from(building.block) + 1,
        production_progress: 0.0,
        transport_progress: 0.0,
        ammo_units: 0.0,
        inventory: Vec::new(),
        power_stored: 0.0,
        power_links: Vec::new(),
        liquid_inventory: Vec::new(),
        stored_liquid: -1,
        liquid_amount: 0.0,
        output_liquid_amount: 0.0,
        junction_items: Vec::new(),
        mass_driver_incoming: Vec::new(),
        mass_driver_rotation: 90.0,
        mass_driver_waiting: Vec::new(),
        payload: None,
        payload_progress: 0.0,
        payload_rotation: 0.0,
        payload_accum: Vec::new(),
        health: 0.0,
        door_open: false,
        shield: 0.0,
        light_color: -1_900_545,
        memory: Vec::new(),
        duct_rec_dir: 0,
        unloader_offset: 0,
        conveyor_items: Vec::new(),
        factory_command: None,
        stack_state: 0,
        stack_link: -1,
        stack_cooldown: 0.0,
        generation: 0,
    }
}

pub(crate) fn enemy_circle_radius(unit_type: i16) -> Option<f32> {
    match unit_type {
        15 => Some(60.0), // Flare
        16 => Some(40.0), // Horizon bomber
        _ => None,
    }
}

pub(crate) fn move_enemy_in_attack_orbit(
    enemy: &mut EnemyUnit,
    target_x: f32,
    target_y: f32,
    radius: f32,
    delta_ticks: f32,
) {
    let outward_x = enemy.x - target_x;
    let outward_y = enemy.y - target_y;
    let distance = outward_x.hypot(outward_y).max(0.001);
    let tangent_x = -outward_y / distance;
    let tangent_y = outward_x / distance;
    let radial = ((distance - radius) / radius.max(1.0)).clamp(-1.0, 1.0);
    let desired_x = tangent_x - outward_x / distance * radial;
    let desired_y = tangent_y - outward_y / distance * radial;
    let desired_length = desired_x.hypot(desired_y).max(0.001);
    let velocity_x = desired_x / desired_length * enemy.move_speed;
    let velocity_y = desired_y / desired_length * enemy.move_speed;
    enemy.velocity_x = velocity_x;
    enemy.velocity_y = velocity_y;
    enemy.x += velocity_x * delta_ticks;
    enemy.y += velocity_y * delta_ticks;
    enemy.rotation = velocity_y.atan2(velocity_x).to_degrees();
}

/// AI stand-in for FlyingFollowAI (quell 52 / disrupt 54) and HugAI
/// (renale 56 / latum 57): shadow the nearest friendly unit whose
/// `EnemySpec.health` ("large" proxy; hitSize is not tabulated for the
/// Erekir ids) is strictly greater than the follower's own, staying within
/// `TETHER_FOLLOW_DISTANCE` world units. Movement-only preference: attacks,
/// abilities and player/logic authority are unchanged. Deterministic:
/// distance ties break on unit id.
pub(crate) const TETHER_FOLLOW_UNITS: &[i16] = &[52, 54, 56, 57];
pub(crate) const TETHER_FOLLOW_DISTANCE: f32 = 40.0;

/// Precomputed follower -> ally-position map for one simulation tick. Runs
/// as a read-only pass so callers never hold an enemies write guard while it
/// iterates (DashMap DM rule).
pub(crate) fn tether_follow_targets(world: &DynamicWorld) -> HashMap<i32, (f32, f32)> {
    let followers: Vec<_> = world
        .enemies
        .iter()
        .filter(|unit| TETHER_FOLLOW_UNITS.contains(&unit.unit_type))
        .filter(|unit| {
            !crate::network::units::unit_is_player_controlled(world, unit.id)
                && !crate::network::units::unit_bound_to_logic(world, unit.id)
        })
        .map(|unit| (unit.id, unit.team, unit.x, unit.y, unit.unit_type))
        .collect();
    let mut targets = HashMap::new();
    for (id, team, x, y, unit_type) in followers {
        let Some(own) = enemy_spec(unit_type) else {
            continue;
        };
        let mut best: Option<(f32, i32, f32, f32)> = None;
        let mut already_close = false;
        for other in world.enemies.iter() {
            if other.team != team || other.id == id || other.entity_class == 39 {
                continue;
            }
            let Some(spec) = enemy_spec(other.unit_type) else {
                continue;
            };
            if spec.health <= own.health {
                continue;
            }
            let distance = (other.x - x).hypot(other.y - y);
            if distance <= TETHER_FOLLOW_DISTANCE {
                // Already shadowing a large ally: hold this spot.
                already_close = true;
                break;
            }
            let better = match best {
                None => true,
                Some((best_distance, best_id, _, _)) => {
                    distance < best_distance || (distance == best_distance && other.id < best_id)
                }
            };
            if better {
                best = Some((distance, other.id, other.x, other.y));
            }
        }
        if already_close {
            targets.insert(id, (x, y));
        } else if let Some((_, _, ally_x, ally_y)) = best {
            targets.insert(id, (ally_x, ally_y));
        }
    }
    targets
}

#[derive(Clone, Copy)]
pub(crate) enum SupportRepairTarget {
    Unit(i32),
    Building(i32),
}

pub(crate) fn apply_enemy_support_abilities(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) {
    let simulation_time = *world.game_state.simulation_time.read();
    let crossed = |period: f32| {
        (simulation_time / period).floor()
            > ((simulation_time - delta_ticks.max(0.0)).max(0.0) / period).floor()
    };
    let supports: Vec<_> = world
        .enemies
        .iter()
        .filter(|enemy| matches!(enemy.unit_type, 3 | 5..=8 | 21 | 24 | 27 | 30..=32))
        .map(|enemy| (enemy.unit_type, enemy.team, enemy.x, enemy.y, enemy.id))
        .collect();
    for (unit_type, team, x, y, id) in supports {
        if unit_type == 3 {
            // Scepter ShieldRegenFieldAbility(25, 250, 60, 60): every 60 ticks
            // add 25 shield (cap 250) to allies within 60 tiles.
            if crossed(60.0) {
                let allies: Vec<_> = world
                    .enemies
                    .iter()
                    .filter(|ally| ally.team == team && (ally.x - x).hypot(ally.y - y) <= 60.0)
                    .map(|ally| ally.id)
                    .collect();
                for ally_id in allies {
                    if let Some(mut ally) = world.enemies.get_mut(&ally_id) {
                        ally.shield = (ally.shield + 25.0).min(250.0);
                    }
                }
            }
            continue;
        }
        if unit_type == 8 {
            // Vela RepairBeamWeapon("repair-beam-weapon-center-large", 158.1):
            // repairSpeed 1.4, bullet maxRange 120, reload 1. Official weapon
            // defaults keep targetUnits=true / targetBuildings=false, so the
            // beam continuously heals the nearest damaged allied unit by
            // 1.4 HP/tick; buildings are NOT repaired (documented deviation
            // from the earlier task description).
            let unit_targets: Vec<_> = world
                .enemies
                .iter()
                .filter(|ally| ally.id != id && ally.team == team)
                .filter_map(|ally| {
                    let maximum = enemy_max_health(&ally);
                    let distance = (ally.x - x).hypot(ally.y - y);
                    (distance <= 120.0 && ally.health < maximum)
                        .then_some((distance, ally.id, maximum))
                })
                .collect();
            if let Some((_, target_id, maximum)) =
                unit_targets.into_iter().min_by(|l, r| l.0.total_cmp(&r.0))
            {
                if let Some(mut ally) = world.enemies.get_mut(&target_id) {
                    ally.health = (ally.health + 1.4 * delta_ticks.max(0.0)).min(maximum);
                }
            }
            continue;
        }
        // Nova / poly / oct RepairFieldAbility table (spawn.rs, desktop.jar
        // 159.7 dump): every `reload` ticks heal `amount` flat HP to EVERY
        // damaged allied unit within `range` (Units.nearby includes the
        // owner; buildings are not healed).
        if let Some((amount, reload, range)) = repair_field_spec(unit_type) {
            if crossed(reload) {
                let allies: Vec<_> = world
                    .enemies
                    .iter()
                    .filter(|ally| {
                        ally.team == team
                            && ally.health < enemy_max_health(ally)
                            && (ally.x - x).hypot(ally.y - y) <= range
                    })
                    .map(|ally| ally.id)
                    .collect();
                for ally_id in allies {
                    if let Some(mut ally) = world.enemies.get_mut(&ally_id) {
                        ally.health = (ally.health + amount).min(enemy_max_health(&ally));
                    }
                }
                if unit_type == 24 && team == 1 {
                    for mut player in world.players.iter_mut() {
                        if possessed_unit_id(world, player.unit_id).is_some() {
                            continue;
                        }
                        if !player.dead
                            && player.health < 150.0
                            && (player.x - x).hypot(player.y - y) <= range
                        {
                            player.health = (player.health + amount).min(150.0);
                        }
                    }
                }
            }
            continue;
        }
        if unit_type == 31 {
            if crossed(360.0) {
                let allies: Vec<_> = world
                    .enemies
                    .iter()
                    .filter(|ally| ally.team == team && (ally.x - x).hypot(ally.y - y) <= 60.0)
                    .map(|ally| ally.id)
                    .collect();
                for ally_id in allies {
                    if let Some(mut ally) = world.enemies.get_mut(&ally_id) {
                        let overdrive_duration = ally
                            .statuses
                            .iter()
                            .find(|entry| entry.effect == 14)
                            .map(|entry| entry.time.max(360.0))
                            .unwrap_or(360.0);
                        crate::network::units::StatusContainer::apply_status(
                            &mut *ally,
                            14,
                            overdrive_duration,
                        );
                    }
                }
                if team == 1 {
                    for mut player in world.players.iter_mut() {
                        if possessed_unit_id(world, *player.key()).is_some() {
                            continue;
                        }
                        if !player.dead && (player.x - x).hypot(player.y - y) <= 60.0 {
                            let overdrive_duration = player
                                .statuses
                                .iter()
                                .find(|entry| entry.effect == 14)
                                .map(|entry| entry.time.max(360.0))
                                .unwrap_or(360.0);
                            crate::network::units::StatusContainer::apply_status(
                                &mut *player,
                                14,
                                overdrive_duration,
                            );
                        }
                    }
                }
            }
            continue;
        }
        if matches!(unit_type, 30 | 32) {
            let (repair_range, repair_speed) = if unit_type == RETUSA.unit_type {
                (120.0, 0.75)
            } else {
                (130.0, 0.7)
            };
            let unit_targets = world
                .enemies
                .iter()
                .filter(|ally| ally.id != id && ally.team == team)
                .filter_map(|ally| {
                    let maximum = enemy_max_health(&ally);
                    let distance = (ally.x - x).hypot(ally.y - y);
                    (distance <= repair_range && ally.health < maximum).then_some((
                        distance,
                        SupportRepairTarget::Unit(ally.id),
                        maximum,
                    ))
                });
            let dynamic_targets = world.tiles.iter().filter_map(|tile| {
                if tile.block == 0 || tile.team != team {
                    return None;
                }
                let maximum = crate::game::content::block_health(tile.block);
                let health = dynamic_tile_health(&tile);
                let target_x = (tile.position >> 16) as i16 as f32 * 8.0;
                let target_y = tile.position as i16 as f32 * 8.0;
                let distance = (target_x - x).hypot(target_y - y);
                (distance <= repair_range
                    && health < maximum
                    && !building_heal_suppressed(world, tile.position, tile.block))
                .then_some((
                    distance,
                    SupportRepairTarget::Building(tile.position),
                    maximum,
                ))
            });
            let base_targets = world.base_buildings.iter().filter_map(|building| {
                if building.team != team {
                    return None;
                }
                let maximum = crate::game::content::block_health(building.block);
                let target_x = (building.position >> 16) as i16 as f32 * 8.0;
                let target_y = building.position as i16 as f32 * 8.0;
                let distance = (target_x - x).hypot(target_y - y);
                (distance <= repair_range
                    && building.health < maximum
                    && !building_heal_suppressed(world, building.position, building.block))
                .then_some((
                    distance,
                    SupportRepairTarget::Building(building.position),
                    maximum,
                ))
            });
            let target = unit_targets
                .chain(dynamic_targets)
                .chain(base_targets)
                .min_by(|left, right| left.0.total_cmp(&right.0));
            if let Some((_, target, maximum)) = target {
                let amount = repair_speed * delta_ticks.max(0.0);
                match target {
                    SupportRepairTarget::Unit(target_id) => {
                        if let Some(mut ally) = world.enemies.get_mut(&target_id) {
                            ally.health = (ally.health + amount).min(maximum);
                        }
                    }
                    SupportRepairTarget::Building(position) => {
                        if let Some(health) =
                            heal_building_for_team(world, position, team, 0.0, amount)
                        {
                            if let Ok(frame) =
                                encode_build_health_update_frame(&[(position, health)])
                            {
                                out.broadcast(frame);
                            }
                        }
                    }
                }
            }
            continue;
        }
        if unit_type == QUASAR.unit_type {
            // ForceFieldAbility(60, 0.4, 500, 360): regen on unit.shield.
            // Bullet absorption lives in quasar_force_field_absorb; oct's
            // area shield (world.force_fields) is a separate unit and is
            // not rewritten here.
            if let Some(mut quasar) = world.enemies.get_mut(&id) {
                quasar.shield = (quasar.shield + 0.4 * delta_ticks).min(500.0);
            }
            continue;
        }
        // Pulsar/Bryde ShieldRegenFieldAbility(20, 40, reload, 60). Nova's
        // RepairFieldAbility lives in the repair_field_spec table above.
        let (period, heal, shield_amount, shield_cap): (f32, Option<f32>, Option<f32>, f32) =
            match unit_type {
                6 => (300.0, None, Some(20.0), 40.0),
                27 => (240.0, None, Some(20.0), 40.0),
                _ => continue,
            };
        if !crossed(period) {
            continue;
        }
        let allies: Vec<_> = world
            .enemies
            .iter()
            .filter(|ally| ally.team == team && (ally.x - x).hypot(ally.y - y) <= 60.0)
            .map(|ally| ally.id)
            .collect();
        for ally_id in allies {
            if let Some(mut ally) = world.enemies.get_mut(&ally_id) {
                if let Some(amount) = heal {
                    ally.health = (ally.health + amount).min(enemy_max_health(&ally));
                } else if let Some(amount) = shield_amount {
                    if ally.shield < shield_cap {
                        ally.shield = (ally.shield + amount).min(shield_cap);
                    }
                }
            }
        }
    }
}

pub(crate) fn enemy_max_health(enemy: &EnemyUnit) -> f32 {
    enemy_spec(enemy.unit_type)
        .map(|spec| spec.health)
        .unwrap_or(enemy.health)
}

/// Save slots contain durable world state only. Loading cancels transient actions
/// so clients cannot receive invisible in-flight damage or half-finished builds
/// after they reconnect and rebuild their world stream.
pub(crate) fn cancel_transient_world_actions(world: &DynamicWorld) {
    world.projectiles.clear();
    world.pending_projectiles.clear();
    world.weapon_aims.clear();
    world.pending_builds.clear();
    world.pending_breaks.clear();
    // Team plans are the visual half of PendingBuild, not durable work by
    // themselves. Keeping them after cancelling pending work creates ghosts
    // that can never advance (plans>0 while pending=0).
    world.team_build_plans.write().teams.clear();
    for mut session in world.player_sessions.iter_mut() {
        session.active_plans.clear();
    }
}

pub(crate) fn restore_base_buildings(
    world: &DynamicWorld,
    saved_health: &[PersistedBaseBuildingHealth],
) {
    let saved: HashMap<_, _> = saved_health
        .iter()
        .map(|entry| (entry.position, entry.health))
        .collect();
    world.base_buildings.clear();
    for template in &world.base_building_templates {
        if world
            .tiles
            .get(&template.position)
            .is_some_and(|tile| tile.block == 0)
        {
            continue;
        }
        let maximum = crate::game::content::block_health(template.block);
        let health = saved
            .get(&template.position)
            .copied()
            .filter(|health| health.is_finite() && (0.0..=maximum).contains(health))
            .unwrap_or(template.health);
        world.base_buildings.insert(
            template.position,
            BaseBuildingState {
                health,
                inventory: Vec::new(),
                ..template.clone()
            },
        );
    }
}

/// WaveSpawner ground spread (`tilesize * 2`).
const WAVE_GROUND_SPREAD: f32 = 16.0;
/// WaveSpawner.spawnEffect: unmoving then invincible.
const SPAWN_UNMOVING_TICKS: f32 = 30.0;
const SPAWN_INVINCIBLE_TICKS: f32 = 60.0;
/// WaveSpawner.doShockwave damage (Damage.damage with air=true).
const SPAWN_SHOCKWAVE_DAMAGE: f32 = 99_999_999.0;

pub(crate) fn spawn_wave(world: &DynamicWorld, out: &dyn crate::network::outbound::FrameEmit) {
    // ASTRA W06: Logic.runWave increments the wave even when nobody appears.
    let wave = world.game_state.wave.fetch_add(1, Ordering::Relaxed);
    world.game_state.game_stats.write().waves_lasted += 1;
    let now = *world.game_state.simulation_time.read();
    world
        .game_state
        .extras
        .spawner_until
        .store((now + 121.0) as u32, Ordering::Relaxed);
    let groups = if world.wave_rules.read().is_default() {
        initial_official_wave_groups(wave - 1)
    } else {
        map_wave_spawns(wave - 1, &world.wave_rules.read())
    };
    let spawn_points = wave_spawn_points(world);
    let (wave_team, drop_zone) = {
        let rules = world.wave_rules.read();
        (rules.wave_team, rules.drop_zone_radius)
    };
    // ASTRA W03: one shockwave per overlay, not per unit and not at cores.
    let overlays = world.enemy_spawns.read().clone();
    for &(tile_x, tile_y) in &overlays {
        crate::network::combat::apply_allied_splash_damage_for_team(
            world,
            out,
            wave_team,
            f32::from(tile_x) * 8.0,
            f32::from(tile_y) * 8.0,
            SPAWN_SHOCKWAVE_DAMAGE,
            drop_zone,
            1.0,
            -1,
            0.0,
            1.0,
        );
    }
    let mut spawned = 0u32;
    for group in groups {
        // ASTRA W02: amount is per eligible overlay. A missing filter yields
        // zero units for that group — never fall back to every overlay.
        let spawns: Vec<(i16, i16)> = if group.spawn >= 0 {
            let (sx, sy) = ((group.spawn >> 16) as i16, (group.spawn & 0xffff) as i16);
            spawn_points
                .iter()
                .copied()
                .filter(|(x, y)| *x == sx && *y == sy)
                .collect()
        } else {
            spawn_points.clone()
        };
        let team = group.team.unwrap_or(wave_team);
        for &(tile_x, tile_y) in &spawns {
            for _ in 0..group.amount {
                let id = world.next_enemy_id.fetch_add(1, Ordering::Relaxed);
                insert_wave_unit(world, &group, team, tile_x, tile_y, id, wave);
                spawned += 1;
            }
        }
    }
    world
        .game_state
        .enemies_count
        .store(hostile_unit_count(world), Ordering::Relaxed);
    if spawn_points.is_empty() {
        warn!("Wave {wave} incremented with no spawn overlays or cores");
    }
    info!(
        "Spawned official wave {} with {} supported units",
        wave, spawned
    );
}

/// ASTRA W03/W05: geometry, spawnEffect statuses, base stats (not baked).
pub(crate) fn insert_wave_unit(
    world: &DynamicWorld,
    group: &WaveSpawn,
    team: u8,
    tile_x: i16,
    tile_y: i16,
    id: i32,
    wave: u32,
) {
    let flying = crate::game::content::unit_movement(group.spec.unit_type).flying;
    let (base_x, base_y) = crate::network::simulation::remaining::flyer_spawn_world(
        world,
        tile_x,
        tile_y,
        group.spec.unit_type,
    );
    let (x, y) = if flying {
        (base_x, base_y)
    } else {
        let (jx, jy) = ground_spawn_jitter(id, wave);
        (base_x + jx, base_y + jy)
    };
    let cx = world.width as f32 * 4.0;
    let cy = world.height as f32 * 4.0;
    let rotation = (cy - y).atan2(cx - x).to_degrees();
    let payloads = group
        .payloads
        .iter()
        .filter_map(|unit_type| payload_unit_for_wave(*unit_type, team))
        .map(CarriedPayload::Unit)
        .collect();
    let mut unit = EnemyUnit {
        id,
        unit_type: group.spec.unit_type,
        entity_class: group.spec.entity_class,
        team,
        x,
        y,
        rotation,
        health: group.spec.health,
        shield: group.shield,
        status_effect: group.status_effect,
        status_duration: f32::MAX,
        statuses: Vec::new(),
        velocity_x: 0.0,
        velocity_y: 0.0,
        elevation: if crate::game::content::unit_movement(group.spec.unit_type).flying {
            1.0
        } else {
            0.0
        },
        payloads,
        flag: 0.0,
        items: group.items.clone(),
        mine_progress: 0.0,
        attack_reload: 0.0,
        secondary_attack_reload: 0.0,
        tertiary_attack_reload: 0.0,
        quaternary_attack_reload: 0.0,
        move_speed: group.spec.speed,
        attack_damage: group.spec.attack_damage,
        attack_reload_time: group.spec.attack_reload,
        attack_range: group.spec.attack_range,
        authority: UnitAuthority::DefaultAi,
        build_plans: Vec::new(),
        update_building: true,
        missile_retarget: 0.0,
        missile_target: None,
        missile_shooter: None,
        navanax_emp_reload: [0.0; 2],
        navanax_emp_side: [false; 2],
        navanax_lasers: Default::default(),
        missile_source_position: None,
        missile_source_generation: None,
        missile_time: 0.0,
        status_agg: Default::default(),
        ability_data: Vec::new(),
        drown_progress: 0.0,
        stored_order: None,
    };
    if group.status_effect >= 0 {
        crate::network::units::StatusContainer::apply_status(
            &mut unit,
            group.status_effect,
            f32::MAX,
        );
    }
    apply_wave_spawn_effect(&mut unit);
    world.enemies.insert(id, unit);
    world.register_unit_group(id);
}

fn apply_wave_spawn_effect(unit: &mut EnemyUnit) {
    crate::network::units::StatusContainer::apply_status(
        unit,
        crate::game::status::STATUS_UNMOVING,
        SPAWN_UNMOVING_TICKS,
    );
    crate::network::units::StatusContainer::apply_status(
        unit,
        crate::game::status::STATUS_INVINCIBLE,
        SPAWN_INVINCIBLE_TICKS,
    );
}

fn ground_spawn_jitter(unit_id: i32, wave: u32) -> (f32, f32) {
    let mut rng = crate::network::combat::DetRand::new(
        ((unit_id as u64) << 32) ^ u64::from(wave) ^ 0xA24B_A9D7,
    );
    let angle = rng.unit_f32() * std::f32::consts::TAU;
    let len = rng.unit_f32() * WAVE_GROUND_SPREAD;
    (angle.cos() * len, angle.sin() * len)
}

fn wave_spawn_points(world: &DynamicWorld) -> Vec<(i16, i16)> {
    let mut points = world.enemy_spawns.read().clone();
    let (at_cores, team) = {
        let rules = world.wave_rules.read();
        (rules.waves_spawn_at_cores, rules.wave_team)
    };
    if !at_cores {
        return points;
    }
    if let Some(list) = world.team_core_lists.get(&team) {
        for core in list.iter() {
            let spawn = ((core.position >> 16) as i16, core.position as i16);
            if !points.contains(&spawn) {
                points.push(spawn);
            }
        }
    }
    points
}

fn payload_unit_for_wave(unit_type: i16, team: u8) -> Option<EnemyUnit> {
    let spec = enemy_spec(unit_type)?;
    Some(EnemyUnit {
        id: 0,
        unit_type: spec.unit_type,
        entity_class: spec.entity_class,
        team,
        x: 0.0,
        y: 0.0,
        rotation: -90.0,
        health: spec.health,
        shield: 0.0,
        status_effect: -1,
        status_duration: f32::MAX,
        statuses: Vec::new(),
        velocity_x: 0.0,
        velocity_y: 0.0,
        elevation: if crate::game::content::unit_movement(spec.unit_type).flying {
            1.0
        } else {
            0.0
        },
        payloads: Vec::new(),
        flag: 0.0,
        items: Vec::new(),
        mine_progress: 0.0,
        attack_reload: 0.0,
        secondary_attack_reload: 0.0,
        tertiary_attack_reload: 0.0,
        quaternary_attack_reload: 0.0,
        move_speed: spec.speed,
        attack_damage: spec.attack_damage,
        attack_reload_time: spec.attack_reload,
        attack_range: spec.attack_range,
        authority: UnitAuthority::DefaultAi,
        build_plans: Vec::new(),
        update_building: true,
        missile_retarget: 0.0,
        missile_target: None,
        missile_shooter: None,
        navanax_emp_reload: [0.0; 2],
        navanax_emp_side: [false; 2],
        navanax_lasers: Default::default(),
        missile_source_position: None,
        missile_source_generation: None,
        missile_time: 0.0,
        status_agg: Default::default(),
        ability_data: Vec::new(),
        drown_progress: 0.0,
        stored_order: None,
    })
}

/// Official `UnitComp.updateDrowning`: deep liquid floors accumulate
/// `drownTime` and kill the unit at 0.999 (audit H4).
pub(crate) fn simulate_drowning(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) -> bool {
    let delta = delta_ticks.max(0.0);
    if delta <= 0.0 {
        return false;
    }
    let mut drowned = Vec::new();
    let mut changed = false;
    for mut unit in world.enemies.iter_mut() {
        let movement = crate::game::content::unit_movement(unit.unit_type);
        let flying = movement.flying || unit.elevation >= 0.09;
        let can_drown = !flying && !movement.naval;
        let floor = floor_at(world, unit.x, unit.y);
        let drown_time = crate::game::content::floor_drown_time(floor);
        if can_drown && drown_time > 0.0 {
            let hit = movement.hit_size.max(0.0001);
            let multiplier =
                crate::game::content::drown_time_multiplier(unit.unit_type).max(0.0001);
            unit.drown_progress += delta / (hit / 8.0 * drown_time * multiplier);
            if unit.drown_progress >= 0.999 {
                drowned.push(unit.id);
            }
            changed = true;
        } else if unit.drown_progress > 0.0 {
            unit.drown_progress = (unit.drown_progress - delta / 50.0).max(0.0);
            changed = true;
        }
        unit.drown_progress = unit.drown_progress.clamp(0.0, 1.0);
    }
    for id in drowned {
        crate::network::combat::kill_enemy(world, out, id);
        changed = true;
    }
    // Core-alpha is flying; possessed grounded units drown via `enemies`.
    // Any leftover grounded player avatar still accumulates drownTime (H4).
    let mut drowned_players = Vec::new();
    for session in world.player_sessions.iter() {
        if matches!(session.controlled_unit, ControlledUnit::Standard(_)) {
            continue;
        }
        if world.enemies.contains_key(&session.unit_id) {
            continue;
        }
        let movement = crate::game::content::unit_movement(35);
        let flying = movement.flying;
        let floor = floor_at(world, session.x, session.y);
        let drown_time = crate::game::content::floor_drown_time(floor);
        let key = session.unit_id;
        if !flying && drown_time > 0.0 {
            let hit = movement.hit_size.max(0.0001);
            let multiplier = crate::game::content::drown_time_multiplier(35).max(0.0001);
            let mut progress = world
                .game_state
                .extras
                .player_drown
                .get(&key)
                .map(|entry| *entry)
                .unwrap_or(0.0);
            progress += delta / (hit / 8.0 * drown_time * multiplier);
            if progress >= 0.999 {
                drowned_players.push(key);
                world.game_state.extras.player_drown.remove(&key);
            } else {
                world
                    .game_state
                    .extras
                    .player_drown
                    .insert(key, progress.min(1.0));
            }
            changed = true;
        } else if let Some(progress) = world.game_state.extras.player_drown.get(&key).map(|e| *e) {
            let next = (progress - delta / 50.0).max(0.0);
            if next <= 0.0 {
                world.game_state.extras.player_drown.remove(&key);
            } else {
                world.game_state.extras.player_drown.insert(key, next);
            }
            changed = true;
        }
    }
    for unit_id in drowned_players {
        crate::network::combat::damage_player(world, out, unit_id, 9999.0, -1, 0.0);
        changed = true;
    }
    changed
}
