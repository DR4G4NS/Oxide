//! Unit mining / repair / heal / navigation helpers plus the small tile/core
//! lookup leaves they depend on. The listener adapter re-exports these
//! through crate::network::listener::*.

pub(crate) mod player;

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, VecDeque};

use crate::network::buildings::snapshot::dynamic_tile_health;
use crate::network::economy::building_heal_suppressed;
use crate::network::units::EnemySpec;
use crate::network::world::{
    core_tile, core_world, core_world_for_team, team_core_snapshot, DynamicTile, DynamicWorld,
    EnemyNavigationTarget, EnemyUnit, NavigationField,
};

use crate::network::buildings::construction::dynamic_at;
use crate::network::combat::enemy::{base_building_at, navigation_index};
use crate::network::combat::unit_combat::unit_collision_layer;

/// Sensor and entity sync must agree about the actual mining beam.
pub(crate) fn active_mine_tile(
    world: &DynamicWorld,
    enemy: &EnemyUnit,
    controlling_player: Option<&crate::network::world::SessionPlayer>,
) -> Option<i32> {
    // A cold save exposes the recorded tile before the first validation.
    // A later controller tile always supersedes the previous one.
    let target = match controlling_player {
        Some(player) => player.mining_position,
        None => match controller_tile(world, enemy) {
            Some(pos) => Some(pos),
            None => return enemy.restored_activity.as_ref().and_then(|a| a.tile(world)),
        },
    };
    target.filter(|&position| {
        let Some(stats) = crate::game::unit_types::unit_stats(enemy.unit_type) else {
            return false;
        };
        let x = (position >> 16) as f32 * 8.0;
        let y = position as i16 as f32 * 8.0;
        crate::game::within(x, y, enemy.x, enemy.y, stats.mine_range)
            && crate::network::units::mining::unit_mine_result(world, stats, position).is_some()
    })
}

/// A lethal hit ends controller updates. A flying miner keeps working
/// with its last selected tile until impact or an invalid target.
pub(crate) fn keep_beam(world: &DynamicWorld, unit: &mut EnemyUnit) {
    if let Some(tile) = controller_tile(world, unit) {
        unit.restored_activity.get_or_insert_default().mine = Some(tile);
    }
}

pub(super) fn controller_tile(world: &DynamicWorld, enemy: &EnemyUnit) -> Option<i32> {
    use crate::network::world::UnitAuthority;
    if matches!(enemy.authority, UnitAuthority::Logic { .. }) {
        logic_mine_tile(world, enemy.id)
    } else {
        world
            .game_state
            .extras
            .builders
            .get(&enemy.id)
            .and_then(|builder| builder.prebuild.beam)
            .or_else(|| {
                world
                    .mono_mining_targets
                    .get(&enemy.id)
                    .and_then(|target| target.mine_tile)
            })
    }
}

/// Older checkpoints encoded a mining order in the movement slot.
pub(crate) fn logic_mine_tile(world: &DynamicWorld, id: i32) -> Option<i32> {
    if let Some(tile) = world
        .game_state
        .extras
        .logic_controls
        .get(&id)
        .and_then(|c| c.mine_tile)
    {
        return Some(tile);
    }
    let order = world.unit_orders.get(&id)?;
    if order.target_kind != 6 {
        return None;
    }
    let x = crate::network::combat::enemy::world_to_tile(order.target_x?);
    let y = crate::network::combat::enemy::world_to_tile(order.target_y?);
    ((0..world.width).contains(&x) && (0..world.height).contains(&y)).then_some((x << 16) | y)
}

/// MinerComp.getMineResult, independent of the issuing controller.
pub(crate) fn unit_mine_result(
    world: &DynamicWorld,
    stats: &crate::game::unit_types::UnitStats,
    position: i32,
) -> Option<(i16, u8)> {
    let drop = if stats.mine_floor
        && crate::network::buildings::construction::effective_block(world, position) == 0
    {
        crate::network::wire::raw_mine_result(world, position)
    } else if stats.mine_walls {
        crate::network::economy::wall_ore_drop(world, position)
    } else {
        None
    };
    drop.filter(|&(_, hardness)| i16::from(hardness) <= i16::from(stats.mine_tier))
}

pub(crate) fn mine_rate(
    world: &DynamicWorld,
    team: u8,
    stats: &crate::game::unit_types::UnitStats,
) -> f32 {
    let rules = world.wave_rules.read();
    stats.mine_speed
        * rules.unit_mine_speed_multiplier.max(0.0)
        * rules.team_rule(team).unit_mine_speed_multiplier.max(0.0)
}

pub(crate) fn mine_cost(stats: &crate::game::unit_types::UnitStats, hardness: u8) -> f32 {
    50.0 + 15.0
        * if stats.mine_hardness_scaling {
            f32::from(hardness)
        } else {
            1.0
        }
}

use crate::game::unit_types::UnitStats;
use crate::network::core_inventory::ITEM_COUNT;
use std::collections::BTreeMap;

/// BlockIndexer visits quadrants in x-major order and only compares the
/// first tile in each quadrant. Positions inside a quadrant start in map
/// iteration order. Removing a tile swaps in the last one (unordered IntSeq).
const QUADRANT: i32 = 20;

#[derive(Default)]
struct OreLayer {
    quadrants: BTreeMap<(i32, i32), Vec<i32>>,
    hardness: u8,
}

impl OreLayer {
    fn insert(&mut self, cell: (i32, i32), pos: i32, hardness: u8) {
        self.hardness = hardness;
        self.quadrants.entry(cell).or_default().push(pos);
    }

    fn remove(&mut self, cell: (i32, i32), pos: i32) {
        if let Some(positions) = self.quadrants.get_mut(&cell) {
            if let Some(i) = positions.iter().position(|&p| p == pos) {
                positions.swap_remove(i);
                if positions.is_empty() {
                    self.quadrants.remove(&cell);
                }
            }
        }
    }

    fn closest(&self, x: f32, y: f32) -> Option<i32> {
        self.quadrants
            .values()
            .map(|positions| positions[0])
            .min_by(|&a, &b| {
                let distance = |pos: i32| {
                    let dx = (pos >> 16) as f32 * 8.0 - x;
                    let dy = pos as i16 as f32 * 8.0 - y;
                    dx * dx + dy * dy
                };
                distance(a).total_cmp(&distance(b))
            })
    }

    fn available(&self, tier: i8) -> bool {
        !self.quadrants.is_empty() && i16::from(self.hardness) <= i16::from(tier)
    }
}

#[derive(Default)]
pub(crate) struct OreIndex {
    floor: [OreLayer; ITEM_COUNT],
    wall: [OreLayer; ITEM_COUNT],
}

impl OreIndex {
    fn build(world: &DynamicWorld) -> Self {
        let mut index = Self::default();
        let mut blocks = world.base_blocks.clone();
        let mut apply = |pos: i32, block: i16| {
            let (x, y) = (pos >> 16, i32::from(pos as i16));
            if (0..world.width).contains(&x) && (0..world.height).contains(&y) {
                if let Some(b) = blocks.get_mut((y * world.width + x) as usize) {
                    *b = block;
                }
            }
        };
        crate::network::buildings::construction::visit_map_cells(world, |pos, tile| {
            apply(pos, tile.block)
        });
        for build in world.pending_builds.iter() {
            apply(build.position, build.block);
            for &pos in &build.occupied {
                apply(pos, build.block);
            }
        }
        let extras = &world.game_state.extras;
        let edited = !extras.floor_overrides.is_empty() || !extras.overlay_overrides.is_empty();
        for y in 0..world.height {
            for x in 0..world.width {
                let offset = (y * world.width + x) as usize;
                let (floor, overlay) = if edited {
                    (
                        crate::network::combat::floor_at_tile(world, x, y),
                        crate::network::combat::overlay_at_tile(world, x, y),
                    )
                } else {
                    (
                        world.floors.get(offset).copied().unwrap_or(0),
                        world.overlays.get(offset).copied().unwrap_or(0),
                    )
                };
                index.add(
                    (x << 16) | y,
                    floor,
                    overlay,
                    blocks.get(offset).copied().unwrap_or(0),
                );
            }
        }
        index
    }

    fn cell(pos: i32) -> (i32, i32) {
        ((pos >> 16) / QUADRANT, i32::from(pos as i16) / QUADRANT)
    }

    fn add(&mut self, pos: i32, floor: i16, overlay: i16, block: i16) {
        let (layer, drop) = if block == 0 {
            (
                &mut self.floor,
                crate::game::content::floor_drop(floor, overlay),
            )
        } else {
            (
                &mut self.wall,
                crate::game::content::wall_drop(block, overlay),
            )
        };
        if let Some((item, hardness)) = drop {
            if let Some(ore) = layer.get_mut(item as usize) {
                ore.insert(Self::cell(pos), pos, hardness);
            }
        }
    }

    pub(crate) fn has_floor_ore(&self, item: usize) -> bool {
        self.floor
            .get(item)
            .is_some_and(|layer| !layer.quadrants.is_empty())
    }

    pub(crate) fn can_mine(&self, stats: &UnitStats, item: i16) -> bool {
        let id = item as usize;
        (stats.mine_floor
            && self
                .floor
                .get(id)
                .is_some_and(|layer| layer.available(stats.mine_tier)))
            || (stats.mine_walls
                && self
                    .wall
                    .get(id)
                    .is_some_and(|layer| layer.available(stats.mine_tier)))
    }

    pub(crate) fn closest(&self, x: f32, y: f32, item: i16, wall: bool) -> Option<i32> {
        let layer = if wall { &self.wall } else { &self.floor };
        layer.get(item as usize)?.closest(x, y)
    }
}

pub(crate) fn ore_index(world: &DynamicWorld) -> parking_lot::RwLockReadGuard<'_, OreIndex> {
    world
        .mineable_ore
        .get_or_init(|| parking_lot::RwLock::new(OreIndex::build(world)))
        .read()
}

/// A console load can replace the entire map behind an existing index.
pub(crate) fn reload_ores(world: &DynamicWorld) {
    if let Some(index) = world.mineable_ore.get() {
        let restored = OreIndex::build(world);
        *index.write() = restored;
    }
}

/// Called after the tile is changed. A world with no miners or ore queries
/// pays no indexing cost until the first lookup, including during save load.
pub(crate) fn update_ore_index(world: &DynamicWorld, positions: &[i32], block: i16) {
    let Some(index) = world.mineable_ore.get() else {
        return;
    };
    for &pos in positions {
        let x = pos >> 16;
        let y = i32::from(pos as i16);
        let floor = crate::network::combat::floor_at_tile(world, x, y);
        let overlay = crate::network::combat::overlay_at_tile(world, x, y);
        let mut index = index.write();
        for layer in &mut index.floor {
            layer.remove(OreIndex::cell(pos), pos);
        }
        for layer in &mut index.wall {
            layer.remove(OreIndex::cell(pos), pos);
        }
        index.add(pos, floor, overlay, block);
    }
}

pub(crate) fn nearest_mineable_ore(
    world: &DynamicWorld,
    x: f32,
    y: f32,
    item: i16,
) -> Option<(i32, i16, u8, f32, f32)> {
    let index = ore_index(world);
    let position = index.closest(x, y, item, false)?;
    Some((
        position,
        item,
        index.floor[item as usize].hardness,
        (position >> 16) as f32 * 8.0,
        position as i16 as f32 * 8.0,
    ))
}

/// State of MinerAI, separate from the weapon mount timers and the unit's
/// own mine timer. Tile (0,0) is valid, so absence uses Option.
#[derive(Default, Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(crate) struct MiningTarget {
    pub(crate) item: Option<i16>,
    pub(crate) ore: Option<i32>,
    pub(crate) mine_tile: Option<i32>,
    pub(crate) item_elapsed: f32,
    pub(crate) ore_elapsed: f32,
    pub(crate) returning: bool,
}

pub(crate) fn nearest_mining_core(
    world: &DynamicWorld,
    unit: &EnemyUnit,
) -> Option<(i32, f32, f32)> {
    let cores = team_core_snapshot(world, unit.team);
    // A coreless MSAV keeps a fallback spawn coordinate but no health.
    // Only old single-core worlds can still have a live health mirror.
    if !world.strategy.map_has_cores
        && cores.is_empty()
        && unit.team == 1
        && world.cores.is_empty()
        && world.team_core_lists.is_empty()
        && *world.game_state.core_health.read() > 0.
    {
        let (x, y) = core_world_for_team(world, 1);
        return Some((world.core_position, x, y));
    }
    cores
        .into_iter()
        .filter(|core| core.health > 0.0)
        .map(|core| {
            let offset = if crate::game::content::block_size(core.block) % 2 == 0 {
                4.0
            } else {
                0.0
            };
            (
                core.position,
                (core.position >> 16) as f32 * 8.0 + offset,
                core.position as i16 as f32 * 8.0 + offset,
            )
        })
        .min_by(|a, b| {
            let dist = |p: &(i32, f32, f32)| (p.1 - unit.x).powi(2) + (p.2 - unit.y).powi(2);
            dist(a).total_cmp(&dist(b))
        })
}

/// Fx.itemTransfer.lifetime. InputHandler.transferItemToUnit schedules the
/// actual addition with Time.run, even in headless mode.
pub(crate) const MINED_ITEM_DELAY: f32 = 12.0;

pub(crate) fn advance_mining_transfers(world: &DynamicWorld, delta: f32) -> bool {
    let mut due = Vec::new();
    world
        .game_state
        .extras
        .pending_mined_items
        .lock()
        .retain_mut(|transfer| {
            transfer.remaining -= delta.max(0.0);
            if transfer.remaining > 0.0 {
                true
            } else {
                due.push(*transfer);
                false
            }
        });
    let mut changed = false;
    for transfer in due {
        changed |= player::receive(world, transfer);
    }
    changed
}

/// MinerComp runs before the AI selects the next target. The previous
/// mineTile can offload its full stack without entering the return phase.
pub(crate) fn advance_mine_tile(
    world: &DynamicWorld,
    snapshot: &EnemyUnit,
    position: i32,
    delta: f32,
) -> bool {
    let Some(progress) = world.enemies.get(&snapshot.id).map(|u| u.mine_progress) else {
        return false;
    };
    let mut beam = Beam {
        progress,
        delivered: false,
    };
    let working = mine(world, snapshot, position, delta, &mut beam);
    if let Some(mut u) = world.enemies.get_mut(&snapshot.id) {
        beam.apply(&mut u);
    }
    working
}

struct Beam {
    progress: f32,
    delivered: bool,
}

impl Beam {
    fn apply(self, unit: &mut EnemyUnit) {
        unit.mine_progress = self.progress;
        if self.delivered {
            unit.clear_stack();
        }
    }
}

/// Mining runs before construction, the fall's smoke and the impact
/// test. Its timer belongs to this body even when its AI will not run.
pub(crate) fn falling_work(world: &DynamicWorld, unit: &mut EnemyUnit, dt: f32) {
    let Some(position) = controller_tile(world, unit)
        .or_else(|| unit.restored_activity.as_ref().and_then(|a| a.mine))
    else {
        return;
    };
    if crate::network::simulation::units::builder::actively_building(world, unit) {
        return;
    }
    let mut beam = Beam {
        progress: unit.mine_progress,
        delivered: false,
    };
    let working = mine(world, unit, position, dt, &mut beam);
    beam.apply(unit);
    if working {
        return;
    }
    unit.cancel_restored_mining();
    if let Some(mut c) = world.game_state.extras.logic_controls.get_mut(&unit.id) {
        c.mine_tile = None;
    }
    if let Some(mut b) = world.game_state.extras.builders.get_mut(&unit.id) {
        b.prebuild.beam = None;
    }
    if let Some(mut target) = world.mono_mining_targets.get_mut(&unit.id) {
        target.mine_tile = None;
    }
}

fn sample_mining(world: &DynamicWorld, added: f32) {
    // The mining effect and the two transfer coordinates share the
    // simulation's random sequence even on a headless server.
    let mut random = world.game_state.extras.destruction.lock();
    let chance = 0.035 * added;
    if chance >= 1. || random.rand.next_float() < chance {
        random.rand.range(2.);
        random.rand.range(2.);
    }
}

fn transfer_origin(world: &DynamicWorld, x: f32, y: f32) -> (f32, f32) {
    let mut random = world.game_state.extras.destruction.lock();
    (x + random.rand.range(4.), y + random.rand.range(4.))
}

fn mine(
    world: &DynamicWorld,
    snapshot: &EnemyUnit,
    position: i32,
    delta: f32,
    beam: &mut Beam,
) -> bool {
    let Some(stats) = crate::game::unit_types::unit_stats(snapshot.unit_type) else {
        return false;
    };
    let x = (position >> 16) as f32 * 8.0;
    let y = position as i16 as f32 * 8.0;
    let Some((item, hardness)) = unit_mine_result(world, stats, position) else {
        beam.progress = 0.;
        return false;
    };
    let mut accepts = true;
    if let Some(&(held, amount)) = snapshot.items.iter().find(|&&(_, n)| n > 0) {
        accepts = held == item && amount < stats.item_capacity;
        if !accepts {
            if let Some((core, _, _)) = nearest_mining_core(world, snapshot)
                .filter(|&(_, cx, cy)| crate::game::within(cx, cy, snapshot.x, snapshot.y, 220.0))
            {
                let accepted = crate::network::core_inventory::delivery::at_core(
                    world,
                    snapshot.team,
                    core,
                    held,
                    amount,
                    false,
                );
                if accepted > 0 {
                    beam.delivered = true;
                    let (sx, sy) = transfer_origin(world, x, y);
                    accepts = true;
                    if let Ok(frame) = crate::network::wire::encode_transfer_item_to_frame(
                        snapshot.id,
                        held,
                        accepted,
                        sx,
                        sy,
                        core,
                    ) {
                        world.game_state.extras.queue_call(frame);
                    }
                }
            }
        }
    }
    let added = delta.max(0.0) * mine_rate(world, snapshot.team, stats);
    // A miner returning to the core can still have last tick's mineTile.
    // The transfer check precedes validMine's distance check.
    if !crate::game::within(x, y, snapshot.x, snapshot.y, stats.mine_range) {
        beam.progress = 0.0;
        return false;
    }
    sample_mining(world, added);
    beam.progress += added;
    if beam.progress < mine_cost(stats, hardness) {
        return true;
    }
    beam.progress = 0.0;
    crate::network::simulation::campaign::mined(world, snapshot.team, item);
    if accepts {
        transfer_origin(world, x, y);
        world.game_state.extras.pending_mined_items.lock().push(
            crate::state::game_state::MinedItem {
                remaining: MINED_ITEM_DELAY,
                avatar: None,
                unit_id: snapshot.id,
                item,
            },
        );
    }
    accepts
}

pub(crate) fn heal_building_for_team(
    world: &DynamicWorld,
    position: i32,
    team: u8,
    percent: f32,
    amount: f32,
) -> Option<f32> {
    heal_owned_building(world, position, team, percent, amount, true)
}

/// Direct Healthc.heal is independent of a projector's own ability to
/// operate. EnergyFieldAbility has already filtered its candidates.
pub(crate) fn heal_direct(
    world: &DynamicWorld,
    position: i32,
    team: u8,
    amount: f32,
) -> Option<f32> {
    heal_owned_building(world, position, team, 0., amount, false)
}

fn heal_owned_building(
    world: &DynamicWorld,
    position: i32,
    team: u8,
    percent: f32,
    amount: f32,
    check_suppression: bool,
) -> Option<f32> {
    if let Some(mut tile) = world.tiles.get_mut(&position) {
        if tile.block == 0
            || tile.team != team
            || (check_suppression && building_heal_suppressed(world, position, tile.block))
        {
            return None;
        }
        let maximum = crate::game::content::block_health(tile.block);
        let current = dynamic_tile_health(&tile);
        let health = (current + maximum * percent / 100.0 + amount).min(maximum);
        if health <= current {
            return None;
        }
        tile.health = health;
        world.strategy.health.mark_building(position);
        return Some(health);
    }
    let mut building = world.base_buildings.get_mut(&position)?;
    if building.team != team
        || (check_suppression && building_heal_suppressed(world, position, building.block))
    {
        return None;
    }
    let maximum = crate::game::content::block_health(building.block);
    let health = (building.health + maximum * percent / 100.0 + amount).min(maximum);
    if health <= building.health {
        return None;
    }
    building.health = health;
    world.strategy.health.mark_building(position);
    Some(health)
}

#[derive(Clone, Copy)]
pub(crate) struct UnitAvoidanceRequest {
    id: i32,
    tile_x: i32,
    tile_y: i32,
    radius: f32,
}

pub(crate) fn unit_avoidance_requests(world: &DynamicWorld) -> Vec<UnitAvoidanceRequest> {
    let rules = world.wave_rules.read();
    world
        .enemies
        .iter()
        .filter(|u| {
            rules.is_ai_team(u.team)
                && !rules.team_rule(u.team).rts_ai
                && unit_collision_layer(u) == 0
        })
        .map(|u| UnitAvoidanceRequest {
            id: u.id,
            tile_x: crate::network::combat::enemy::world_to_tile(u.x),
            tile_y: crate::network::combat::enemy::world_to_tile(u.y),
            radius: crate::game::content::unit_movement(u.unit_type).hit_size * 0.6 / 8. * 2.,
        })
        .collect()
}

pub(crate) fn navigation_tile_avoided(
    requests: &[UnitAvoidanceRequest],
    current_id: i32,
    tile_x: i32,
    tile_y: i32,
) -> bool {
    requests.iter().any(|other| {
        if other.id >= current_id {
            return false;
        }
        let dx = tile_x - other.tile_x;
        let dy = tile_y - other.tile_y;
        (dx * dx + dy * dy) as f32 <= other.radius * other.radius
    })
}

/// Inspect the first obstruction on a ground route for pathfinding tests.
#[cfg(test)]
pub(crate) fn enemy_navigation_target(
    world: &DynamicWorld,
    enemy: &EnemyUnit,
    avoidance: &[UnitAvoidanceRequest],
) -> EnemyNavigationTarget {
    let class = crate::network::combat::enemy::NavigationClass::for_unit(enemy.unit_type);
    let legs = class == crate::network::combat::enemy::NavigationClass::Legs;
    let costs = crate::network::combat::navigation_field_class(world, class);
    let x = crate::network::combat::enemy::world_to_tile_in_map(enemy.x, world.width);
    let y = crate::network::combat::enemy::world_to_tile_in_map(enemy.y, world.height);
    let Some(mut index) = navigation_index(world, x, y) else {
        return EnemyNavigationTarget {
            building: None,
            movement: (enemy.x, enemy.y),
        };
    };
    let mut first_step = None;
    let maximum_steps = ((world.width + world.height).max(1) * 2) as usize;
    for _ in 0..maximum_steps {
        let current_cost = costs[index];
        if current_cost == 0 {
            break;
        }
        let next = if first_step.is_none() {
            choose_flow_step(&costs, world.width, world.height, index, |candidate| {
                let candidate_x = candidate as i32 % world.width;
                let candidate_y = candidate as i32 / world.width;
                !navigation_tile_avoided(avoidance, enemy.id, candidate_x, candidate_y)
            })
        } else {
            choose_flow_step(&costs, world.width, world.height, index, |_| true)
        };
        let Some(next) = next else {
            break;
        };
        let next_x = next as i32 % world.width;
        let next_y = next as i32 / world.width;
        first_step.get_or_insert((next_x as f32 * 8.0, next_y as f32 * 8.0));
        let position = (next_x << 16) | (next_y as u16 as i32);
        if !legs {
            if let Some(tile) = dynamic_at(world, position).filter(|tile| {
                tile.block != 0
                    && tile.team == world.wave_rules.read().default_team
                    && crate::game::content::block_navigation(tile.block).solid
            }) {
                return EnemyNavigationTarget {
                    building: Some((tile.position, next_x as f32 * 8.0, next_y as f32 * 8.0)),
                    movement: first_step.unwrap(),
                };
            }
            if let Some(building) = base_building_at(world, position).filter(|building| {
                building.team == world.wave_rules.read().default_team
                    && crate::game::content::block_navigation(building.block).solid
            }) {
                let x = (building.position >> 16) as i16 as f32 * 8.0;
                let y = building.position as i16 as f32 * 8.0;
                return EnemyNavigationTarget {
                    building: Some((building.position, x, y)),
                    movement: first_step.unwrap(),
                };
            }
        }
        index = next;
    }
    EnemyNavigationTarget {
        building: None,
        movement: first_step.unwrap_or((enemy.x, enemy.y)),
    }
}

/// First flow-field step toward an arbitrary world point (Pathfinder
/// `PositionTarget`). Flying units go straight; grounded/naval units walk
/// the destination field so concave walls do not stall command/squad orders.
pub(crate) fn first_flow_step_toward(
    world: &DynamicWorld,
    enemy: &EnemyUnit,
    goal_x: f32,
    goal_y: f32,
    avoidance: &[UnitAvoidanceRequest],
) -> (f32, f32) {
    if crate::game::content::unit_movement(enemy.unit_type).flying || enemy.elevation >= 0.09 {
        return (goal_x, goal_y);
    }
    let class = crate::network::combat::enemy::NavigationClass::for_unit(enemy.unit_type);
    let costs = crate::network::combat::navigation_field_toward(
        world,
        class,
        crate::network::combat::enemy::world_to_tile_in_map(goal_x, world.width),
        crate::network::combat::enemy::world_to_tile_in_map(goal_y, world.height),
        enemy.team,
    );
    let x = crate::network::combat::enemy::world_to_tile_in_map(enemy.x, world.width);
    let y = crate::network::combat::enemy::world_to_tile_in_map(enemy.y, world.height);
    let Some(index) = navigation_index(world, x, y) else {
        return (goal_x, goal_y);
    };
    let next = choose_flow_step(&costs, world.width, world.height, index, |candidate| {
        let candidate_x = candidate as i32 % world.width;
        let candidate_y = candidate as i32 / world.width;
        !navigation_tile_avoided(avoidance, enemy.id, candidate_x, candidate_y)
    });
    match next {
        Some(next) => {
            let next_x = next as i32 % world.width;
            let next_y = next as i32 / world.width;
            (next_x as f32 * 8.0, next_y as f32 * 8.0)
        }
        None => (enemy.x, enemy.y),
    }
}

pub(crate) fn choose_flow_step(
    field: &crate::network::combat::enemy::NavigationGrid,
    width: i32,
    height: i32,
    index: usize,
    allowed: impl FnMut(usize) -> bool,
) -> Option<usize> {
    if *field.get(index)? >= u32::MAX / 4 {
        return None;
    }
    let next = sample_navigation_step(field, width, height, index, allowed, |i| field.passable[i])?;
    (!field.dangerous[next] || field.dangerous[index]).then_some(next)
}

pub(crate) fn choose_navigation_step_with(
    costs: &[u32],
    width: i32,
    height: i32,
    index: usize,
    allowed: impl FnMut(usize) -> bool,
) -> Option<usize> {
    sample_navigation_step(costs, width, height, index, allowed, |i| {
        costs[i] < u32::MAX / 4
    })
}

fn sample_navigation_step(
    costs: &[u32],
    width: i32,
    height: i32,
    index: usize,
    mut allowed: impl FnMut(usize) -> bool,
    passable: impl Fn(usize) -> bool,
) -> Option<usize> {
    let current_cost = *costs.get(index)?;
    let current_x = index as i32 % width;
    let current_y = index as i32 / width;
    let at = |x: i32, y: i32| {
        (x >= 0 && y >= 0 && x < width && y < height).then_some((y * width + x) as usize)
    };

    [
        (1, 0),
        (1, 1),
        (0, 1),
        (-1, 1),
        (-1, 0),
        (-1, -1),
        (0, -1),
        (1, -1),
    ]
    .into_iter()
    .filter_map(|(dx, dy)| {
        let next = at(current_x + dx, current_y + dy)?;
        if costs[next] >= current_cost || !allowed(next) || !passable(next) {
            return None;
        }
        if dx != 0 && dy != 0 {
            let horizontal = at(current_x + dx, current_y)?;
            let vertical = at(current_x, current_y + dy)?;
            if !passable(horizontal) || !passable(vertical) {
                return None;
            }
        }
        Some(next)
    })
    .min_by_key(|next| costs[*next])
}

pub(crate) fn choose_navigation_step(
    costs: &[u32],
    width: i32,
    height: i32,
    index: usize,
) -> Option<usize> {
    choose_navigation_step_with(costs, width, height, index, |_| true)
}
