//! Enemy AI / wave spawn / base handling. The collision leaf lookups and
//! support/effect helpers live here with their consumers; the listener
//! adapter re-exports them through crate::network::listener::*.

mod deployment;
#[cfg(test)]
pub(crate) use deployment::flyer_origin;
pub(crate) use deployment::{last_ground_spawn, spawn_effect, spawn_wave, spawn_wave_at};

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

pub(crate) fn hostile_unit_count(world: &DynamicWorld) -> u32 {
    census(world, |_| {})
}

fn census(world: &DynamicWorld, mut present: impl FnMut(u8)) -> u32 {
    let wave_team = world.wave_rules.read().wave_team;
    let mut counts = |team, kind| {
        present(team);
        team == wave_team && crate::game::unit_types::unit_type_is_enemy(kind)
    };
    // Logic samples Groups.unit before the update, including falling
    // aircraft. A passenger never enters that group until it is dropped.
    let falling = world
        .game_state
        .extras
        .destruction
        .lock()
        .visible_falls()
        .filter(|wreck| counts(wreck.unit.team, wreck.unit.unit_type))
        .count();
    let live = world
        .enemies
        .iter()
        .filter(|u| counts(u.team, u.unit_type))
        .count();
    (live + falling).try_into().unwrap_or(u32::MAX)
}

/// Logic samples the wave team's group once per server update, even
/// when paused. The wave clock and next StateSnapshot share this value.
pub(crate) fn sample_hostiles(world: &DynamicWorld, present: impl FnMut(u8)) -> u32 {
    let count = census(world, present);
    world
        .game_state
        .enemies_count
        .store(count, std::sync::atomic::Ordering::Relaxed);
    count
}

/// Direct commands and standalone updates do not have a surrounding
/// frame. During a frame, a spawn or removal becomes visible next time.
pub(crate) fn refresh_hostiles(world: &DynamicWorld) {
    if world.strategy.frame_hostiles.lock().is_none() {
        sample_hostiles(world, |_| {});
    }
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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

pub(crate) const CONTROL_GRID_CAPACITY: usize = 8;

/// A bounded cache owned by one world; revisions are local to that world.
#[derive(Default)]
pub(crate) struct TowardNavigationCache {
    revision: u64,
    dimensions: (i32, i32),
    fields: Vec<TowardNavigationEntry>,
    controls: Vec<(NavigationClass, u8, Arc<ControlCosts>)>,
}

impl TowardNavigationCache {
    /// Share the current grids in eviction order without keeping the
    /// navigation mutex while copying the sectors of each flow field.
    pub(crate) fn active_controls(
        &self,
        w: &DynamicWorld,
    ) -> Vec<(NavigationClass, u8, Arc<ControlCosts>)> {
        if self.revision == w.navigation_revision.load(Ordering::Relaxed)
            && self.dimensions == (w.width, w.height)
        {
            self.controls.clone()
        } else {
            Vec::new()
        }
    }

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
    pub flows: parking_lot::Mutex<crate::network::units::unit_orders::flow::Fields>,
    pub terrain: Vec<u32>,
    pub dangerous: Vec<bool>,
}

pub(crate) fn build_control_costs(
    world: &DynamicWorld,
    class: NavigationClass,
    team: u8,
) -> ControlCosts {
    let cells = navigation_cells(world);
    ControlCosts {
        flows: Default::default(),
        terrain: (0..cells.len())
            .map(|i| path_cell_cost(world, &cells, i, class, team, true))
            .collect(),
        dangerous: cells.iter().map(|c| c.dangerous).collect(),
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
    if cache.controls.len() >= CONTROL_GRID_CAPACITY {
        cache.controls.remove(0);
    }
    cache.controls.push((class, team, costs.clone()));
    costs
}

struct TowardNavigationEntry {
    class: NavigationClass,
    team: u8,
    goal: Option<(i32, i32)>,
    refresh: Option<std::time::Instant>,
    costs: Arc<NavigationGrid>,
}

/// Core fields have several sources. Sources can change without tile
/// mutations, for example when a rule toggles the wave spawn markers.
pub(crate) fn enemy_goals_field(
    world: &DynamicWorld,
    class: NavigationClass,
    team: u8,
    goals: Vec<usize>,
) -> Arc<NavigationGrid> {
    let mut cache = world.toward_navigation.lock();
    cache.observe(world);
    if let Some(found) = cache
        .fields
        .iter()
        .find(|f| f.class == class && f.team == team && f.goal.is_none() && f.costs.goals == goals)
    {
        return found.costs.clone();
    }
    let costs = Arc::new(build_navigation_grid(world, class, goals, team));
    cache
        .fields
        .retain(|f| f.goal.is_some() || f.class != class || f.team != team);
    if cache.fields.len() >= 16 {
        cache.fields.remove(0);
    }
    cache.fields.push(TowardNavigationEntry {
        class,
        team,
        goal: None,
        refresh: None,
        costs: costs.clone(),
    });
    costs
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
        entry.class == class && entry.team == agent_team && entry.goal == Some((goal_x, goal_y))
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
        goal: Some((goal_x, goal_y)),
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
    near_solid: bool,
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

pub(crate) const NO_PATH: u32 = u32::MAX / 4;

/// Snapshot positions before looking up neighbours. No map guards are kept
/// during field expansion, and every terrain property is evaluated once.
fn navigation_cells(world: &DynamicWorld) -> Vec<PathCell> {
    use crate::game::content::{block_navigation, building_check_solid};
    let total = (world.width * world.height).max(0) as usize;
    let mut buildings = vec![None; total];
    let mut apply = |position: i32, block: i16, team: u8, health: f32, solid: bool| {
        if let Some(i) = navigation_index(world, position >> 16, i32::from(position as i16)) {
            buildings[i] = Some((block, team, health, solid));
        }
    };
    for building in world.base_buildings.iter() {
        for &pos in std::iter::once(&building.position).chain(&building.occupied) {
            apply(
                pos,
                building.block,
                building.team,
                building.health,
                building_check_solid(building.block, false),
            );
        }
    }
    crate::network::buildings::construction::visit_map_cells(world, |pos, tile| {
        apply(
            pos,
            tile.block,
            tile.team,
            dynamic_tile_health(tile),
            tile.check_solid(),
        );
    });
    let core_capture = world.wave_rules.read().core_capture;
    let floors_changed = !world.game_state.extras.floor_overrides.is_empty();
    let remembered = world.strategy.near_solid.read();
    buildings
        .into_iter()
        .enumerate()
        .map(|(i, building)| {
            let floor_id = if floors_changed {
                floor_at_tile(world, i as i32 % world.width, i as i32 / world.width)
            } else {
                world.floors.get(i).copied().unwrap_or(0)
            };
            let (block, owner, hp, blocked) = building.unwrap_or_else(|| {
                let block = world.base_blocks.get(i).copied().unwrap_or(0);
                (block, 0, 0., building_check_solid(block, false))
            });
            let floor = block_navigation(floor_id);
            let nav = block_navigation(block);
            let solid = floor.solid || blocked;
            PathCell {
                near_solid: remembered.contains(&i),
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
    let mut near_solid = cell.near_solid;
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

pub(crate) fn base_origins(templates: &[BaseBuildingState]) -> HashMap<i32, i32> {
    let mut index = HashMap::new();
    for template in templates {
        for &cell in &template.occupied {
            index.insert(cell, template.position);
        }
        index.insert(template.position, template.position);
    }
    index
}

pub(crate) fn base_building_at(world: &DynamicWorld, position: i32) -> Option<BaseBuildingState> {
    if let Some(index) = &world.strategy.base_origins {
        // Look up current health, owner and existence at the mapped origin.
        // A template alone never makes a removed building visible again.
        return world
            .base_buildings
            .get(index.get(&position)?)
            .map(|t| t.clone());
    }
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

pub(crate) fn damage_building(
    world: &DynamicWorld,
    position: i32,
    damage: f32,
) -> Option<(bool, f32)> {
    damage_structure(world, position, damage, 0.0)
}

/// Projectile collisions call this after applying the building damage factor.
/// Unarmored effects such as terrain damage and blasts bypass collision armor.
pub(super) fn damage_structure(
    world: &DynamicWorld,
    position: i32,
    damage: f32,
    armor_multiplier: f32,
) -> Option<(bool, f32)> {
    if let Some(t) = world
        .tiles
        .get(&position)
        .filter(|t| t.block == crate::network::buildings::dummy::BLOCK)
    {
        return Some((false, t.health));
    }
    // BuildingComp.lastDamageTime: feeds RepairBeamWeapon's
    // wasRecentlyDamaged heal modifier.
    world
        .building_last_damage
        .insert(position, *world.game_state.simulation_time.read());
    if let Some(mut tile) = world.tiles.get_mut(&position) {
        let max_health = crate::game::content::block_health(tile.block);
        if tile.health <= 0.0 || tile.health == f32::MAX || !tile.health.is_finite() {
            tile.health = max_health;
        }
        // BulletType.damageMultiplier already applied the shooter's rule at
        // creation. Only the victim's blockHealth divides incoming damage.
        let building_team = tile.team;
        let rules = world.wave_rules.read();
        let team_rule = rules.team_rule(building_team);
        let health_mult = rules.block_health_multiplier * team_rule.block_health_multiplier;
        drop(rules);
        let armor = crate::game::content::block_armor(tile.block) * armor_multiplier;
        let mut damage = apply_unit_armor(damage, armor);
        if tile.block == 244
            && tile.production_progress <= 0.0
            && tile.enabled
            && tile.transport_progress > 0.0
        {
            let absorbed = tile.shield.min(damage).max(0.0);
            tile.shield -= absorbed;
            damage -= absorbed;
            if absorbed > 0.0 && tile.shield <= 0.00001 {
                tile.production_progress =
                    crate::game::content::block_stats(tile.block).break_cooldown;
            }
        }
        if damage > 0.0 {
            tile.health -= if health_mult.abs() <= 0.000001 {
                tile.health + 1.0
            } else {
                damage / health_mult
            };
        }
        let destroyed = tile.health <= 0.0;
        let health = tile.health.max(0.0);
        let destroyed_state = destroyed.then(|| tile.clone());
        drop(tile);
        world.strategy.health.mark_building(position);
        if let Some(building) = destroyed_state {
            remove_dynamic(world, position, building);
        }
        return Some((destroyed, health));
    }
    let mut building = world.base_buildings.get_mut(&position)?;
    let building_team = building.team;
    let rules = world.wave_rules.read();
    let team_rule = rules.team_rule(building_team);
    let health_mult = rules.block_health_multiplier * team_rule.block_health_multiplier;
    drop(rules);
    let armor = crate::game::content::block_armor(building.block) * armor_multiplier;
    let damage = apply_unit_armor(damage, armor);
    building.health -= if health_mult.abs() <= 0.000001 {
        building.health + 1.0
    } else {
        damage / health_mult
    };
    let destroyed = building.health <= 0.0;
    let health = building.health.max(0.0);
    let destroyed_state = destroyed.then(|| building.clone());
    drop(building);
    world.strategy.health.mark_building(position);
    if let Some(building) = destroyed_state {
        remove_base(world, position, building);
    }
    Some((destroyed, health))
}

/// World processors can remove a building irrespective of shielding,
/// health rules and whether its damage handler normally absorbs hits.
pub(crate) fn destroy_building(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    position: i32,
) {
    let tile = world.tiles.get(&position).map(|t| t.clone());
    if let Some(t) = tile.filter(|t| t.block != 0) {
        if crate::game::content::is_core(t.block) {
            super::cores::destroy(world, out, t.team, position);
            return;
        }
        remove_dynamic(world, position, t);
    } else {
        let Some(base) = world.base_buildings.get(&position).map(|t| t.clone()) else {
            return;
        };
        if crate::game::content::is_core(base.block) {
            super::cores::destroy(world, out, base.team, position);
            return;
        }
        remove_base(world, position, base);
    }
    if let Ok(frame) = crate::network::wire::encode_build_destroyed_frame(position) {
        out.broadcast(frame);
    }
}

fn remove_dynamic(world: &DynamicWorld, position: i32, building: DynamicTile) {
    crate::network::simulation::statistics::destroyed(world, building.team, building.block);
    super::destruction::building_death(world, &building);
    building_placement::teardown_building_in_place(world, position);
    crate::network::buildings::plans::destroyed(world, dynamic_building_tombstone(&building));
    // A destroyed core must be re-registered: if another core of the
    // same team survives, it becomes the team's core; otherwise the
    // team is left coreless (game-over path via damage_team_core).
    if matches!(building.block, 339..=344) {
        crate::network::core_inventory::storage::core_destroyed(world, building.team, position);
        reregister_team_core(world, building.team);
    } else {
        crate::network::core_inventory::storage::storage_removed(
            world,
            building.team,
            building.block,
        );
    }
}

fn remove_base(world: &DynamicWorld, position: i32, building: BaseBuildingState) {
    crate::network::simulation::statistics::destroyed(world, building.team, building.block);
    building_placement::retire_base_building(world, position);
    super::destruction::building_death(
        world,
        &DynamicTile {
            position,
            team: building.team,
            block: building.block,
            inventory: building.inventory.clone(),
            ..Default::default()
        },
    );
    world.weapon_aims.remove(&(true, position));
    crate::network::buildings::plans::destroyed(world, base_building_tombstone(&building));
    invalidate_navigation_for_block(world, building.block);
    if matches!(building.block, 339..=344) {
        crate::network::core_inventory::storage::core_destroyed(world, building.team, position);
    } else {
        crate::network::core_inventory::storage::storage_removed(
            world,
            building.team,
            building.block,
        );
    }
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
        light_color: crate::network::world::default_light_color(),
        modifiers: Default::default(),
        building_data: None,
        memory: Vec::new(),
        duct_rec_dir: 0,
        unloader_offset: 0,
        conveyor_items: Vec::new(),
        turret: None,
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
        stored_amount: if crate::network::buildings::construction::is_construct_block(
            building.block,
        ) {
            building.stored_amount.saturating_add(1)
        } else {
            i32::from(building.block) + 1
        },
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
        light_color: crate::network::world::default_light_color(),
        modifiers: Default::default(),
        building_data: None,
        memory: Vec::new(),
        duct_rec_dir: 0,
        unloader_offset: 0,
        conveyor_items: Vec::new(),
        turret: None,
        factory_command: None,
        stack_state: 0,
        stack_link: -1,
        stack_cooldown: 0.0,
        generation: 0,
    }
}

pub(crate) fn apply_enemy_support_abilities(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) {
    super::abilities::advance(world, out, delta_ticks);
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
    *world.game_state.extras.destruction.lock() = Default::default();
    world.weapon_aims.clear();
    world.strategy.player_plans.clear();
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
            .is_some_and(|tile| tile.block != template.block || tile.team != template.team)
            || world
                .tile_footprint
                .get(&template.position)
                .is_some_and(|origin| *origin != template.position)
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
