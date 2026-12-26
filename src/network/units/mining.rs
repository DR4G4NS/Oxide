//! Unit mining / repair / heal / navigation helpers plus the small tile/core
//! lookup leaves they depend on. The listener adapter re-exports these
//! through crate::network::listener::*.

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
use crate::network::combat::enemy::{base_building_at, navigation_index, nearest_player_building};
use crate::network::combat::unit_combat::effective_unit_speed;
use crate::network::combat::unit_combat::unit_collision_layer;
use crate::network::wire::encode_build_health_update_frame;

/// Sensor and entity sync must agree about the actual mining beam.
pub(crate) fn active_mine_tile(
    world: &DynamicWorld,
    enemy: &EnemyUnit,
    controlling_player: Option<&crate::network::world::SessionPlayer>,
) -> Option<i32> {
    use crate::network::world::UnitAuthority;
    // Never scan for new ore during replication. Only show a beam for
    // the live controller's validated target, inside the unit's range.
    if let Some(player) = controlling_player {
        player.mining_position
    } else if matches!(enemy.authority, UnitAuthority::Logic { .. }) {
        logic_mine_tile(world, enemy.id)
    } else {
        world
            .mono_mining_targets
            .get(&enemy.id)
            .and_then(|target| target.mine_tile)
    }
    .filter(|&position| {
        let Some(stats) = crate::game::unit_types::unit_stats(enemy.unit_type) else {
            return false;
        };
        let x = (position >> 16) as f32 * 8.0;
        let y = position as i16 as f32 * 8.0;
        crate::game::within(x, y, enemy.x, enemy.y, stats.mine_range)
            && crate::network::units::mining::unit_mine_result(world, stats, position).is_some()
    })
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

pub(crate) fn move_repair_unit(
    world: &DynamicWorld,
    unit_id: i32,
    x: f32,
    y: f32,
    desired_range: f32,
    delta_ticks: f32,
) -> bool {
    let Some(unit) = world.enemies.get(&unit_id).map(|unit| unit.clone()) else {
        return false;
    };
    let Some((_, target_x, target_y)) =
        crate::network::combat::unit_combat::damaged_allied_building_target(
            world,
            unit.team,
            x,
            y,
            f32::INFINITY,
        )
    else {
        return false;
    };
    if (target_x - x).hypot(target_y - y) > desired_range {
        move_unit_toward(world, unit_id, target_x, target_y, delta_ticks)
    } else if let Some(mut unit) = world.enemies.get_mut(&unit_id) {
        unit.velocity_x = 0.0;
        unit.velocity_y = 0.0;
        unit.rotation = (target_y - y).atan2(target_x - x).to_degrees();
        false
    } else {
        false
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
        for tile in world.tiles.iter() {
            apply(tile.position, tile.block);
            for &pos in &tile.occupied {
                apply(pos, tile.block);
            }
        }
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
#[derive(Default, Clone, Copy)]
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
    if cores.is_empty() && unit.team == 1 && world.cores.is_empty() {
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
const MINED_ITEM_DELAY: f32 = 12.0;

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
                due.push((transfer.unit_id, transfer.item));
                false
            }
        });
    let mut changed = false;
    for (id, item) in due {
        let Some(mut unit) = world.enemies.get_mut(&id) else {
            continue;
        };
        let Some(stats) = crate::game::unit_types::unit_stats(unit.unit_type) else {
            continue;
        };
        let amount = unit
            .items
            .iter()
            .find(|&&(held, _)| held == item)
            .map_or(0, |entry| entry.1);
        unit.items.clear();
        if stats.item_capacity > 0 {
            unit.items
                .push((item, amount.saturating_add(1).min(stats.item_capacity)));
        }
        changed = true;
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
    let Some(stats) = crate::game::unit_types::unit_stats(snapshot.unit_type) else {
        return false;
    };
    let x = (position >> 16) as f32 * 8.0;
    let y = position as i16 as f32 * 8.0;
    let Some((item, hardness)) = unit_mine_result(world, stats, position) else {
        if let Some(mut unit) = world.enemies.get_mut(&snapshot.id) {
            unit.mine_progress = 0.0;
        }
        return false;
    };
    let mut accepts = true;
    if let Some(&(held, amount)) = snapshot.items.iter().find(|&&(_, n)| n > 0) {
        accepts = held == item && amount < stats.item_capacity;
        if !accepts {
            if let Some((core, _, _)) = nearest_mining_core(world, snapshot)
                .filter(|&(_, cx, cy)| crate::game::within(cx, cy, snapshot.x, snapshot.y, 220.0))
            {
                let accepted = crate::network::core_inventory::deposit_core_items(
                    world,
                    snapshot.team,
                    held,
                    amount,
                );
                if accepted > 0 {
                    if let Some(mut unit) = world.enemies.get_mut(&snapshot.id) {
                        unit.items.clear();
                    }
                    accepts = true;
                    if let Ok(frame) = crate::network::wire::encode_transfer_item_to_frame(
                        snapshot.id,
                        held,
                        accepted,
                        x,
                        y,
                        core,
                    ) {
                        world.game_state.extras.queue_call(frame);
                    }
                }
            }
        }
    }
    let added = delta.max(0.0) * mine_rate(world, snapshot.team, stats);
    let Some(mut unit) = world.enemies.get_mut(&snapshot.id) else {
        return false;
    };
    // A miner returning to the core can still have last tick's mineTile.
    // The transfer check precedes validMine's distance check.
    if !crate::game::within(x, y, snapshot.x, snapshot.y, stats.mine_range) {
        unit.mine_progress = 0.0;
        return false;
    }
    unit.mine_progress += added;
    if unit.mine_progress < mine_cost(stats, hardness) {
        return true;
    }
    unit.mine_progress = 0.0;
    drop(unit);
    if accepts {
        world.game_state.extras.pending_mined_items.lock().push(
            crate::state::game_state::MinedItem {
                remaining: MINED_ITEM_DELAY,
                unit_id: snapshot.id,
                item,
            },
        );
    }
    accepts
}

pub(crate) fn move_unit_toward(
    world: &DynamicWorld,
    unit_id: i32,
    target_x: f32,
    target_y: f32,
    delta_ticks: f32,
) -> bool {
    let Some(mut unit) = world.enemies.get_mut(&unit_id) else {
        return false;
    };
    let dx = target_x - unit.x;
    let dy = target_y - unit.y;
    let distance = dx.hypot(dy);
    if distance <= 0.001 {
        return false;
    }
    let speed = effective_unit_speed(&unit);
    let step = (speed * delta_ticks.max(0.0)).min(distance);
    unit.velocity_x = dx / distance * speed;
    unit.velocity_y = dy / distance * speed;
    unit.x += dx / distance * step;
    unit.y += dy / distance * step;
    unit.rotation = dy.atan2(dx).to_degrees();
    true
}

/// Whether `team` has at least one standing damaged building (RepairAI target).
pub(crate) fn team_has_damaged_building(world: &DynamicWorld, team: u8) -> bool {
    world.tiles.iter().any(|tile| {
        tile.block != 0
            && tile.team == team
            && dynamic_tile_health(&tile) < crate::game::content::block_health(tile.block) - 0.0001
    }) || world.base_buildings.iter().any(|building| {
        building.team == team
            && building.health < crate::game::content::block_health(building.block) - 0.0001
    })
}

/// RepairAI / BuilderAI idle retreat: if an enemy is inside `flee_range` and
/// the unit is farther than `retreat_dst` from its core, fly home.
pub(crate) fn unit_idle_retreat(
    world: &DynamicWorld,
    unit: &EnemyUnit,
    flee_range: f32,
    retreat_dst: f32,
    delta_ticks: f32,
) -> bool {
    if world
        .unit_orders
        .get(&unit.id)
        .is_some_and(|order| order.stances & (1_u32 << 6) != 0)
    {
        return false;
    }
    let threatened = world.enemies.iter().any(|other| {
        other.team != unit.team
            && other.id != unit.id
            && other.health > 0.0
            && (other.x - unit.x).hypot(other.y - unit.y) <= flee_range
    });
    if !threatened {
        return false;
    }
    let (core_x, core_y) = crate::network::world::core_world_for_team(world, unit.team);
    if (core_x - unit.x).hypot(core_y - unit.y) <= retreat_dst {
        return false;
    }
    move_unit_toward(world, unit.id, core_x, core_y, delta_ticks)
}

pub(crate) fn heal_buildings_in_radius(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    x: f32,
    y: f32,
    range: f32,
    percent: f32,
) -> bool {
    let mut targets: Vec<i32> = world
        .tiles
        .iter()
        .filter(|tile| tile.block != 0 && tile.team == 1)
        .filter_map(|tile| {
            let target_x = (tile.position >> 16) as i16 as f32 * 8.0;
            let target_y = tile.position as i16 as f32 * 8.0;
            ((target_x - x).hypot(target_y - y) <= range).then_some(tile.position)
        })
        .collect();
    targets.extend(world.base_buildings.iter().filter_map(|building| {
        let target_x = (building.position >> 16) as i16 as f32 * 8.0;
        let target_y = building.position as i16 as f32 * 8.0;
        (building.team == 1 && (target_x - x).hypot(target_y - y) <= range)
            .then_some(building.position)
    }));
    let mut updates = Vec::new();
    for position in targets {
        if let Some(health) = heal_building(world, position, percent, 0.0) {
            updates.push((position, health));
        }
    }
    let (core_x, core_y) = core_world(world);
    let mut core_changed = false;
    if (core_x - x).hypot(core_y - y) <= range {
        let mut health = world.game_state.core_health.write();
        let previous = *health;
        *health = (*health + world.core_max_health * percent / 100.0).min(world.core_max_health);
        core_changed = *health > previous;
    }
    if !updates.is_empty() {
        if let Ok(frame) = encode_build_health_update_frame(&updates) {
            out.broadcast(frame);
        }
        return true;
    }
    core_changed
}

pub(crate) fn heal_nearest_building(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    x: f32,
    y: f32,
    range: f32,
    percent: f32,
) -> bool {
    heal_nearest_building_by(world, out, x, y, range, percent, 0.0)
}

pub(crate) fn heal_nearest_building_flat(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    x: f32,
    y: f32,
    range: f32,
    amount: f32,
) -> bool {
    heal_nearest_building_by(world, out, x, y, range, 0.0, amount)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn heal_nearest_building_by(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    x: f32,
    y: f32,
    range: f32,
    percent: f32,
    amount: f32,
) -> bool {
    let mut candidates: Vec<_> = world
        .tiles
        .iter()
        .filter(|tile| tile.block != 0 && tile.team == 1)
        .filter_map(|tile| {
            let maximum = crate::game::content::block_health(tile.block);
            let current = dynamic_tile_health(&tile);
            let target_x = (tile.position >> 16) as i16 as f32 * 8.0;
            let target_y = tile.position as i16 as f32 * 8.0;
            let distance = (target_x - x).hypot(target_y - y);
            (current < maximum - 0.0001 && distance <= range).then_some((distance, tile.position))
        })
        .collect();
    candidates.extend(world.base_buildings.iter().filter_map(|building| {
        let maximum = crate::game::content::block_health(building.block);
        let target_x = (building.position >> 16) as i16 as f32 * 8.0;
        let target_y = building.position as i16 as f32 * 8.0;
        let distance = (target_x - x).hypot(target_y - y);
        (building.team == 1 && building.health < maximum - 0.0001 && distance <= range)
            .then_some((distance, building.position))
    }));
    let Some((_, position)) = candidates
        .into_iter()
        .min_by(|left, right| left.0.total_cmp(&right.0))
    else {
        return false;
    };
    let Some(health) = heal_building(world, position, percent, amount) else {
        return false;
    };
    if let Ok(frame) = encode_build_health_update_frame(&[(position, health)]) {
        out.broadcast(frame);
    }
    true
}

pub(crate) fn heal_building(
    world: &DynamicWorld,
    position: i32,
    percent: f32,
    amount: f32,
) -> Option<f32> {
    heal_building_for_team(world, position, 1, percent, amount)
}

pub(crate) fn heal_building_for_team(
    world: &DynamicWorld,
    position: i32,
    team: u8,
    percent: f32,
    amount: f32,
) -> Option<f32> {
    if let Some(mut tile) = world.tiles.get_mut(&position) {
        if tile.block == 0
            || tile.team != team
            || building_heal_suppressed(world, position, tile.block)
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
        return Some(health);
    }
    let mut building = world.base_buildings.get_mut(&position)?;
    if building.team != team || building_heal_suppressed(world, position, building.block) {
        return None;
    }
    let maximum = crate::game::content::block_health(building.block);
    let health = (building.health + maximum * percent / 100.0 + amount).min(maximum);
    if health <= building.health {
        return None;
    }
    building.health = health;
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
    world
        .enemies
        .iter()
        .filter(|unit| {
            unit.team == world.wave_rules.read().wave_team && unit_collision_layer(unit) == 0
        })
        .filter_map(|unit| {
            let movement = crate::game::content::unit_movement(unit.unit_type);
            movement.physics.then_some(UnitAvoidanceRequest {
                id: unit.id,
                tile_x: (unit.x / 8.0).floor() as i32,
                tile_y: (unit.y / 8.0).floor() as i32,
                radius: movement.hit_size * 0.6 / 8.0 * 2.0,
            })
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

#[derive(Clone, Copy)]
enum WaveBlockFlag {
    Core,
    Storage,
    Generator,
    LaunchPad,
    Factory,
    Repair,
    Battery,
    Reactor,
    Drill,
    Any,
}

fn block_has_wave_flag(block: i16, flag: WaveBlockFlag) -> bool {
    match flag {
        WaveBlockFlag::Core => crate::network::buildings::snapshot::is_core_block(block),
        WaveBlockFlag::Storage => matches!(block, 345..=348),
        WaveBlockFlag::Generator => matches!(block, 308 | 311 | 313 | 314 | 315 | 316 | 320..=322),
        WaveBlockFlag::LaunchPad => matches!(block, 426 | 427),
        WaveBlockFlag::Factory => matches!(block, 182..=191 | 377..=392),
        WaveBlockFlag::Repair => matches!(block, 245..=249),
        WaveBlockFlag::Battery => matches!(block, 306 | 307 | 317 | 318),
        WaveBlockFlag::Reactor => matches!(block, 315 | 316),
        WaveBlockFlag::Drill => matches!(block, 325..=328 | 337 | 338),
        WaveBlockFlag::Any => block != 0,
    }
}

fn flying_target_flags(unit_type: i16) -> &'static [WaveBlockFlag] {
    match unit_type {
        15 => &[WaveBlockFlag::Generator, WaveBlockFlag::Any],
        16 => &[WaveBlockFlag::Factory, WaveBlockFlag::Any],
        17 => &[
            WaveBlockFlag::LaunchPad,
            WaveBlockFlag::Storage,
            WaveBlockFlag::Battery,
            WaveBlockFlag::Any,
        ],
        18 => &[WaveBlockFlag::Generator, WaveBlockFlag::Core],
        19 => &[
            WaveBlockFlag::Reactor,
            WaveBlockFlag::Battery,
            WaveBlockFlag::Core,
        ],
        23 => &[
            WaveBlockFlag::Battery,
            WaveBlockFlag::Factory,
            WaveBlockFlag::Any,
        ],
        _ => &[WaveBlockFlag::Any],
    }
}

const RANDOM_WAVE_FLAGS: &[WaveBlockFlag] = &[
    WaveBlockFlag::Core,
    WaveBlockFlag::Storage,
    WaveBlockFlag::Generator,
    WaveBlockFlag::LaunchPad,
    WaveBlockFlag::Factory,
    WaveBlockFlag::Repair,
    WaveBlockFlag::Battery,
    WaveBlockFlag::Reactor,
    WaveBlockFlag::Drill,
];

fn nearest_flagged_building(
    world: &DynamicWorld,
    enemy: &EnemyUnit,
    flag: WaveBlockFlag,
) -> Option<(i32, f32, f32)> {
    let defender = world.wave_rules.read().default_team;
    let dynamic = world.tiles.iter().filter_map(|tile| {
        if tile.block == 0 || tile.team != defender || !block_has_wave_flag(tile.block, flag) {
            return None;
        }
        let x = (tile.position >> 16) as i16 as f32 * 8.0;
        let y = tile.position as i16 as f32 * 8.0;
        Some(((x - enemy.x).hypot(y - enemy.y), tile.position, x, y))
    });
    let base = world.base_buildings.iter().filter_map(|building| {
        if building.team != defender || !block_has_wave_flag(building.block, flag) {
            return None;
        }
        let x = (building.position >> 16) as i16 as f32 * 8.0;
        let y = building.position as i16 as f32 * 8.0;
        Some(((x - enemy.x).hypot(y - enemy.y), building.position, x, y))
    });
    dynamic
        .chain(base)
        .min_by(|left, right| left.0.total_cmp(&right.0))
        .map(|(_, position, x, y)| (position, x, y))
}

fn flying_ai_navigation_target(
    world: &DynamicWorld,
    enemy: &EnemyUnit,
    core_x: f32,
    core_y: f32,
) -> EnemyNavigationTarget {
    let core_distance = (core_x - enemy.x).hypot(core_y - enemy.y);
    if core_distance <= enemy.attack_range {
        return EnemyNavigationTarget {
            building: None,
            movement: (core_x, core_y),
        };
    }
    let random = world.wave_rules.read().random_wave_ai;
    let waves = world.wave_rules.read().waves_enabled;
    let wave = world
        .game_state
        .wave
        .load(std::sync::atomic::Ordering::Relaxed);
    if random {
        let seed = u64::from(enemy.unit_type as u16)
            + if waves {
                u64::from(wave)
            } else {
                u64::from(enemy.id as u32)
            };
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(1);
        for _ in 0..5 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let flag = RANDOM_WAVE_FLAGS[(state as usize) % RANDOM_WAVE_FLAGS.len()];
            if let Some((position, x, y)) = nearest_flagged_building(world, enemy, flag) {
                return EnemyNavigationTarget {
                    building: Some((position, x, y)),
                    movement: (x, y),
                };
            }
        }
        if let Some((position, x, y)) = nearest_player_building(world, enemy.x, enemy.y) {
            return EnemyNavigationTarget {
                building: Some((position, x, y)),
                movement: (x, y),
            };
        }
    } else {
        for flag in flying_target_flags(enemy.unit_type) {
            if let Some((position, x, y)) = nearest_flagged_building(world, enemy, *flag) {
                return EnemyNavigationTarget {
                    building: Some((position, x, y)),
                    movement: (x, y),
                };
            }
        }
    }
    EnemyNavigationTarget {
        building: None,
        movement: (core_x, core_y),
    }
}

pub(crate) fn enemy_navigation_target(
    world: &DynamicWorld,
    enemy: &EnemyUnit,
    core_x: f32,
    core_y: f32,
    avoidance: &[UnitAvoidanceRequest],
) -> EnemyNavigationTarget {
    let flying =
        crate::game::content::unit_movement(enemy.unit_type).flying || enemy.elevation >= 0.09;
    if flying {
        return flying_ai_navigation_target(world, enemy, core_x, core_y);
    }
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
