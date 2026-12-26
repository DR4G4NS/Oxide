//! Factory simulation: separators, unit factories, reconstructors, liquid
//! factories, unit caps. The economy facade re-exports through
//! crate::network::economy::*.

use crate::game::content::block_size;
use crate::network::buildings::construction::{block_footprint, dynamic_at};
use crate::network::buildings::snapshot::*;
use crate::network::economy::spec::{
    accept_logistics_item_from, factory_recipe, inventory_add, inventory_count, inventory_remove,
    offset_position,
};
use crate::network::units::*;
use crate::network::wire::encode::{encode_unit_spawn_payload, frame_generated_packet};
use crate::network::wire::tile_config::configured_unit_command;
use crate::network::world::*;
use dashmap::DashMap;

use super::*;

use crate::game::{building::payload as payload_stats, offset_degrees, turn};
use crate::network::buildings::payload::Motion;

const PAYLOAD_ARRIVED: f32 = 0.01;
const PAYLOAD_AT_DEST: f32 = 0.001;

fn unit_block_half(block: i16) -> f32 {
    f32::from(block_size(block)) * 4.0
}

fn set_pay_vector(tile: &mut DynamicTile, x: f32, y: f32) {
    if matches!(tile.block, 402..=409 | 416 | 417) {
        let mut state = Motion::get(tile);
        (state.x, state.y) = (x, y);
        state.store(tile);
    } else if x == 0.0 && y == 0.0 {
        tile.payload_accum.clear();
    } else {
        tile.payload_accum = vec![x, y];
    }
}

/// Initialize every newly received UnitPayload consistently, whether it
/// arrives from another unit block, a conveyor, or a carrying unit.
pub(crate) fn initialize_received_unit_payload(
    tile: &mut DynamicTile,
    source_x: f32,
    source_y: f32,
    rotation: f32,
) {
    let (cx, cy) = building_center(tile.position, tile.block);
    let half = super::payload::entry_limit(tile);
    let (sx, sy, angle) = match tile.payload.as_deref() {
        Some(CarriedPayload::Unit(u)) => (u.x, u.y, u.rotation),
        Some(CarriedPayload::Build(_)) if matches!(tile.block, 402..=409 | 416 | 417) => {
            (source_x, source_y, 0.)
        }
        Some(_) => (source_x, source_y, rotation),
        None => return,
    };
    set_pay_vector(
        tile,
        (sx - cx).clamp(-half, half),
        (sy - cy).clamp(-half, half),
    );
    tile.payload_rotation = angle;
    place_held_unit(tile);
    if is_unit_payload_block(tile.block) {
        if let Some(CarriedPayload::Unit(u)) = tile.payload.as_deref() {
            tile.production_progress = 0.;
            tile.stored_amount = i32::from(u.unit_type) + 1;
        }
    } else if matches!(tile.block, 404 | 405) {
        let mut state = Motion::get(tile);
        tile.payload_accum.clear();
        state.inbound = true;
        state.store(tile);
    } else if matches!(tile.block, 408 | 409) {
        tile.production_progress = 0.;
    }
}

fn approach_vec(current: (f32, f32), dest: (f32, f32), step: f32) -> (f32, f32) {
    let dx = dest.0 - current.0;
    let dy = dest.1 - current.1;
    let distance2 = dx * dx + dy * dy;
    let step2 = step * step;
    if distance2 <= step2 {
        dest
    } else {
        let scale = (step2 / distance2).sqrt();
        (current.0 + dx * scale, current.1 + dy * scale)
    }
}

fn output_dest(tile: &DynamicTile) -> (f32, f32) {
    let half = unit_block_half(tile.block);
    offset_degrees(f32::from(tile.rotation) * 90., half)
}

fn has_arrived(tile: &DynamicTile) -> bool {
    let (x, y) = unit_block_pay_vector(tile);
    x * x + y * y < PAYLOAD_ARRIVED
}

fn front_position(tile: &DynamicTile) -> i32 {
    // Official Building.front: nearby(d4(rotation) * (size/2 + 1)) from the
    // origin tile (odd-sized UnitBlock origins are the centre).
    let trns = i32::from(block_size(tile.block)) / 2 + 1;
    offset_position_by(tile.position, tile.rotation, trns)
}

/// PayloadBlockBuild.updatePayload samples the previous vector and heading.
/// The block then animates its sliders. UnitBlock.dumpPayload calls dump
/// directly at that sampled position.
fn place_held_unit(tile: &mut DynamicTile) {
    let (x, y) = building_center(tile.position, tile.block);
    let (dx, dy) = unit_block_pay_vector(tile);
    if let Some(CarriedPayload::Unit(unit)) = tile.payload.as_deref_mut() {
        unit.x = x + dx;
        unit.y = y + dy;
        if matches!(unit.entity_class, 4 | 17 | 19 | 32) {
            unit.mech_base_rotation.get_or_insert(unit.rotation);
        }
        unit.rotation = tile.payload_rotation;
    }
}

pub(crate) fn apply_move_in(tile: &mut DynamicTile, delta: f32) -> bool {
    let Some(spec) = payload_stats(tile.block).filter(|_| tile.payload.is_some()) else {
        return false;
    };
    place_held_unit(tile);
    if !matches!(tile.block, 404 | 405 | 417) {
        let dest_rot = if spec.rotate {
            f32::from(tile.rotation) * 90.
        } else {
            90.
        };
        tile.payload_rotation = turn(tile.payload_rotation, dest_rot, spec.rotate_speed * delta);
    }
    let next = approach_vec(unit_block_pay_vector(tile), (0.0, 0.0), spec.speed * delta);
    set_pay_vector(tile, next.0, next.1);
    has_arrived(tile)
}

fn apply_move_out_slide(tile: &mut DynamicTile, delta: f32) -> (f32, f32) {
    let spec = payload_stats(tile.block).expect("payload output block");
    let dest = output_dest(tile);
    let dest_rot = f32::from(tile.rotation) * 90.0;
    // A catch-up step represents multiple ticks. Sample the held unit on
    // the last tick of the slide, even if the elapsed delta spans the trip.
    let start = unit_block_pay_vector(tile);
    let ticks = ((start.0 - dest.0).hypot(start.1 - dest.1) / spec.speed)
        .ceil()
        .max(1.0);
    let before = if is_unit_payload_block(tile.block) {
        (delta.min(ticks) - 1.0).max(0.0)
    } else {
        0.
    };
    if before > 0.0 {
        let offset = approach_vec(start, dest, spec.speed * before);
        set_pay_vector(tile, offset.0, offset.1);
        tile.payload_rotation = turn(tile.payload_rotation, dest_rot, spec.rotate_speed * before);
    }
    place_held_unit(tile);
    tile.payload_rotation = turn(
        tile.payload_rotation,
        dest_rot,
        spec.rotate_speed * (delta - before),
    );
    let next = approach_vec(start, dest, spec.speed * delta);
    set_pay_vector(tile, next.0, next.1);
    dest
}

pub(crate) fn unit_allowed_in_payloads(unit_type: i16) -> bool {
    crate::game::unit_types::unit_stats(unit_type).is_some_and(|stats| stats.allowed_in_payloads)
}

pub(crate) fn unit_spawned_by_core(unit_type: i16) -> bool {
    // Official core ships spawn with spawnedByCore=true: Serpulo
    // alpha/beta/gamma and Erekir evoke/incite/emanate.
    matches!(unit_type, 35..=37 | 58..=60)
}

fn unit_tile_position(unit: &EnemyUnit) -> i32 {
    let x = crate::network::combat::enemy::world_to_tile(unit.x);
    let y = crate::network::combat::enemy::world_to_tile(unit.y);
    (x << 16) | (y as u16 as i32)
}

fn unit_on_building_footprint(
    world: &DynamicWorld,
    unit: &EnemyUnit,
    building: &DynamicTile,
) -> bool {
    let tile = unit_tile_position(unit);
    if tile == building.position || building.occupied.contains(&tile) {
        return true;
    }
    block_footprint(world, building.position, building.block)
        .is_some_and(|footprint| footprint.contains(&tile))
}

pub(crate) fn front_accepts_payload(
    world: &DynamicWorld,
    front: &DynamicTile,
    source: &DynamicTile,
    payload: &CarriedPayload,
) -> bool {
    if matches!(front.block, 398..=401) {
        return crate::network::buildings::payload_conveyor::accepts(
            front,
            payload,
            front.position == source.position,
        );
    }
    if front.block == 396 {
        return front.team == source.team
            && super::erekir::assembler_module_accepts_payload(world, front, payload);
    }
    if matches!(front.block, 393..=395) {
        return front.team == source.team
            && super::erekir::assembler_accepts_payload(world, front, payload);
    }
    if matches!(front.block, 404 | 405) {
        return crate::network::buildings::payload_production::accepts(
            world,
            front,
            source.position == front.position,
            payload,
        );
    }
    if front.payload.is_some()
        || (!front.enabled
            && front.position != source.position
            && reconstructor_recipe(front.block).is_some())
    {
        return false;
    }
    if let Some(limit) = payload_block_limit(front.block) {
        if matches!(front.block, 398..=409 | 417)
            && payload_fits_limit(payload, limit)
            && payload_block_accepts(front.block, payload)
        {
            return true;
        }
    }
    if let CarriedPayload::Unit(unit) = payload {
        if reconstructor_recipe(front.block).is_some() {
            // Reconstructor.acceptPayload rejects its output face. The
            // sender's origin is needed here: facing payload blocks may
            // otherwise feed into each other's output sides.
            let (source_x, source_y) = building_center(source.position, source.block);
            let (front_x, front_y) = building_center(front.position, front.block);
            let dx = source_x - front_x;
            let dy = source_y - front_y;
            // Building.relativeTo(Building) chooses the dominant axis of
            // the world centres, with ties on Y and self returning -1.
            let input_face = if dx.abs() > dy.abs() {
                if dx >= 1.0 {
                    Some(0)
                } else if dx <= -1.0 {
                    Some(2)
                } else {
                    None
                }
            } else if dy >= 1.0 {
                Some(1)
            } else if dy <= -1.0 {
                Some(3)
            } else {
                None
            };
            if input_face == Some(front.rotation % 4) {
                return false;
            }
            let Some(output) = reconstructor_upgrade(front.block, unit.unit_type) else {
                return false;
            };
            return !world.wave_rules.read().unit_banned(output);
        }
    }
    false
}

/// Official `PayloadBlockBuild.moveOutPayload` for UnitBlock descendants.
/// Snapshots the tile, slides `payVector`, then either hands the payload to
/// the front acceptor or dumps into the world. Never holds a tile guard
/// while querying another tile.
pub(crate) fn move_out_payload(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    key: i32,
    delta_ticks: f32,
) -> bool {
    let (dest, before) = if let Some(mut tile) = world.tiles.get_mut(&key) {
        if tile.payload.is_none() {
            return false;
        }
        let point = unit_block_pay_vector(&tile);
        (apply_move_out_slide(&mut tile, delta_ticks.max(0.0)), point)
    } else {
        return false;
    };
    let Some(snapshot) = world.tiles.get(&key).map(|tile| tile.clone()) else {
        return false;
    };
    let (px, py) = unit_block_pay_vector(&snapshot);
    let (dx, dy) = (px - dest.0, py - dest.1);
    let distance = (dx * dx + dy * dy).sqrt();
    let progress = 1. - distance / unit_block_half(snapshot.block);
    if progress <= 0.55 {
        return true;
    }
    let front = dynamic_at(world, front_position(&snapshot));
    let can_move = front.as_ref().is_some_and(|t| {
        payload_stats(t.block).is_some_and(|s| s.outputs_payload || s.accepts_payload)
    });
    let can_dump = front.as_ref().is_none_or(|front| {
        !crate::game::content::building_check_solid(front.block, front.door_open)
            || front.position == snapshot.position
    });
    if can_dump && !can_move {
        if let Some(cargo) = snapshot.payload.as_deref() {
            let point = match cargo {
                CarriedPayload::Unit(u) => (u.x, u.y),
                CarriedPayload::Build(_) => {
                    let (x, y) = building_center(snapshot.position, snapshot.block);
                    (x + before.0, y + before.1)
                }
            };
            super::payload::push_output(world, cargo, point, progress);
        }
    }
    if distance > PAYLOAD_AT_DEST {
        return true;
    }

    let now = *world.game_state.simulation_time.read();
    if let Some(to) = front.as_ref().filter(|to| {
        crate::network::buildings::payload_conveyor::transfer(world, &snapshot, to, now)
    }) {
        crate::network::buildings::payload_conveyor::pick(world, out, to, delta_ticks);
        if let Some(mut sender) = world
            .tiles
            .get_mut(&key)
            .filter(|b| b.identity() == snapshot.identity())
        {
            sender.stored_amount = 0;
            if !matches!(sender.block, 406 | 407) {
                sender.production_progress = 0.;
            }
        }
        return true;
    }
    if can_move || !can_dump {
        // A busy receiver or a solid wall leaves the output occupied.
        return true;
    }
    let Some(CarriedPayload::Unit(mut unit)) = snapshot.payload.as_deref().cloned() else {
        return true;
    };
    if !is_unit_payload_block(snapshot.block) {
        let (dx, dy) = offset_degrees(unit.rotation, 0.1);
        unit.x += dx;
        unit.y += dy;
    }
    if !can_create_unit(world, unit.team, unit.unit_type)
        || !payload_dump_world_clear(world, &unit, unit.x, unit.y)
    {
        return true;
    }
    if let Some(mut live) = world.tiles.get_mut(&key) {
        live.payload = None;
        live.stored_amount = 0;
        live.production_progress = 0.0;
    }
    if is_unit_payload_block(snapshot.block) {
        release_held_unit(world, out, &snapshot, unit);
    } else {
        super::payload::launch_unit_payload(&mut unit);
        insert_released_unit(world, out, &snapshot, unit);
    }
    true
}

fn attribute_crafter_boost(world: &DynamicWorld, block: i16, position: i32) -> f32 {
    use crate::game::content::FloorAttribute;
    let (attribute, scale, size, max_boost) = match block {
        184 => (FloorAttribute::Heat, 0.15, 3, 1.0),
        330 => (FloorAttribute::Spores, 1.0, 2, 2.0),
        _ => return 1.0,
    };
    let tile_x = (position >> 16) as i16 as i32;
    let tile_y = position as i16 as i32;
    let mut sum = 0.0;
    for dy in 0..size {
        for dx in 0..size {
            sum += crate::game::content::floor_attribute(
                crate::network::combat::floor_at_tile(world, tile_x + dx, tile_y + dy),
                attribute,
            );
        }
    }
    (1.0 + (sum * scale).min(max_boost)).max(0.0)
}

pub(crate) fn simulate_factories(
    world: &DynamicWorld,
    delta_ticks: f32,
    power: &std::collections::HashMap<i32, f32>,
) -> bool {
    let keys: Vec<_> = world
        .tiles
        .iter()
        .filter(|tile| factory_recipe(tile.block).is_some())
        .map(|tile| *tile.key())
        .collect();
    let mut changed = false;
    for key in keys {
        let Some(snapshot) = world.tiles.get(&key).map(|tile| tile.clone()) else {
            continue;
        };
        let Some(recipe) = factory_recipe(snapshot.block) else {
            continue;
        };
        let has_inputs = recipe
            .inputs
            .iter()
            .all(|(item, amount)| inventory_count(&snapshot.inventory, *item) >= *amount);
        // GenericCrafter checks each output independently. Inputs may
        // occupy all slots of their own type while output is still empty.
        let fits = inventory_count(&snapshot.inventory, recipe.output.0)
            <= recipe.capacity - recipe.output.1;
        if snapshot.enabled && has_inputs && fits {
            let efficiency = power.get(&key).copied().unwrap_or(1.0);
            if efficiency > 0.0 {
                let boost = attribute_crafter_boost(world, snapshot.block, snapshot.position);
                let time_scale = snapshot.modifiers.time_scale;
                let crafted = if let Some(mut factory) = world.tiles.get_mut(&key) {
                    factory.production_progress += delta_ticks * time_scale * efficiency * boost;
                    if factory.production_progress >= recipe.craft_time {
                        factory.production_progress %= recipe.craft_time;
                        for (item, amount) in recipe.inputs {
                            let removed = inventory_remove(&mut factory.inventory, *item, *amount);
                            debug_assert!(removed);
                        }
                        inventory_add(&mut factory.inventory, recipe.output.0, recipe.output.1);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                changed = true;
                if crafted {
                    changed |= dump_factory_output(world, key, recipe.output.0);
                }
            }
        } else {
            changed |= dump_factory_output(world, key, recipe.output.0);
        }
    }
    changed
}

/// Official Separator (Blocks.java v158.1): separator 193 and disassembler
/// 194. On each craft (progress >= craftTime) it consumes its inputs (slag
/// for 193; scrap + slag for 194), picks ONE weighted result at random with a
/// deterministic per-tile seed (SeparatorBuild.updateTile: Mathf.randomSeed(
/// seed++, 0, sum-1)), and offloads it if there is room. Progress advances
/// with getProgressIncrease(craftTime) = edelta()/craftTime (edelta == 1.0 on
/// the headless server, so per-craft liquid amounts are rate*tick * craftTime).
pub(crate) struct SeparatorSpec {
    pub(crate) craft_time: f32,
    pub(crate) results: &'static [(i16, i32)],
    pub(crate) liquid_input: (i16, f32),
    pub(crate) item_input: Option<i16>,
    pub(crate) item_capacity: i32,
}

pub(crate) fn separator_spec(block: i16) -> Option<SeparatorSpec> {
    match block {
        // consumeLiquid(slag, 4/60) per tick * 35t craft = 4/60*35 ≈ 2.3333.
        193 => Some(SeparatorSpec {
            craft_time: 35.0,
            results: &[(0, 5), (1, 3), (3, 2), (6, 2)], // copper, lead, graphite, titanium
            liquid_input: (1, (4.0 / 60.0) * 35.0),     // slag
            item_input: None,
            item_capacity: 10,
        }),
        // consumeLiquid(slag, 0.12) per tick * 15t craft = 1.8; consumeItem scrap.
        194 => Some(SeparatorSpec {
            craft_time: 15.0,
            results: &[(4, 2), (3, 1), (6, 1), (7, 1)], // sand, graphite, titanium, thorium
            liquid_input: (1, 0.12 * 15.0),             // slag
            item_input: Some(8),                        // scrap
            item_capacity: 20,
        }),
        _ => None,
    }
}

pub(crate) fn simulate_separators(
    world: &DynamicWorld,
    delta_ticks: f32,
    power: &std::collections::HashMap<i32, f32>,
) -> bool {
    let keys: Vec<_> = world
        .tiles
        .iter()
        .filter(|tile| separator_spec(tile.block).is_some())
        .map(|tile| *tile.key())
        .collect();
    let mut changed = false;
    for key in keys {
        let Some(snapshot) = world.tiles.get(&key).map(|tile| tile.clone()) else {
            continue;
        };
        let Some(spec) = separator_spec(snapshot.block) else {
            continue;
        };
        let has_liquid = snapshot.liquid_amount + 0.0001 >= spec.liquid_input.1
            && snapshot.stored_liquid == spec.liquid_input.0;
        let has_item = spec
            .item_input
            .is_none_or(|item| inventory_count(&snapshot.inventory, item) >= 1);
        if !has_liquid || !has_item {
            continue;
        }
        let efficiency = power.get(&key).copied().unwrap_or(0.0);
        if efficiency <= 0.0 {
            continue;
        }
        let crafted = if let Some(mut sep) = world.tiles.get_mut(&key) {
            sep.production_progress += delta_ticks * snapshot.modifiers.time_scale * efficiency;
            if sep.production_progress >= spec.craft_time {
                sep.production_progress %= spec.craft_time;
                // consume slag (and scrap for the disassembler)
                sep.liquid_amount = (sep.liquid_amount - spec.liquid_input.1).max(0.0);
                if sep.liquid_amount <= 0.0001 {
                    sep.liquid_amount = 0.0;
                    sep.stored_liquid = -1;
                }
                if let Some(item) = spec.item_input {
                    let _ = inventory_remove(&mut sep.inventory, item, 1);
                }
                true
            } else {
                false
            }
        } else {
            false
        };
        if crafted {
            // Weighted random pick with the official per-tile seed sequence.
            let sum: i32 = spec.results.iter().map(|(_, amount)| *amount).sum();
            let seed = world
                .tiles
                .get(&key)
                .map(|tile| tile.transport_progress as i64)
                .unwrap_or(0) as u64;
            let pick =
                ((seed.wrapping_mul(1103515245).wrapping_add(12345)) >> 16) % sum.max(1) as u64;
            let mut count = 0i32;
            let mut chosen: Option<i16> = None;
            for &(item, amount) in spec.results {
                if pick >= count as u64 && pick < (count + amount) as u64 {
                    chosen = Some(item);
                    break;
                }
                count += amount;
            }
            if let Some(item) = chosen {
                if let Some(mut sep) = world.tiles.get_mut(&key) {
                    sep.transport_progress = ((sep.transport_progress as i32) + 1) as f32;
                    if inventory_count(&sep.inventory, item) < spec.item_capacity {
                        inventory_add(&mut sep.inventory, item, 1);
                    }
                }
            }
            changed = true;
        }
    }
    changed
}

#[derive(Clone, Copy)]
pub(crate) struct UnitFactoryPlan {
    pub(crate) unit_type: i16,
    pub(crate) requirements: &'static [(i16, i32)],
    pub(crate) build_time: f32,
}

struct ProductionRecipe {
    block: i16,
    plan: i16,
    unit_type: i16,
    build_time: f32,
    liquid_id: i16,
    liquid_rate: f32,
    items: Vec<(i16, i32)>,
}

fn production_recipes() -> &'static [ProductionRecipe] {
    static RECIPES: std::sync::LazyLock<Vec<ProductionRecipe>> = std::sync::LazyLock::new(|| {
        include_str!("../../game/unit_production.tsv")
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(|line| {
                let mut fields = line.split('\t');
                ProductionRecipe {
                    block: fields.next().unwrap().parse().unwrap(),
                    plan: fields.next().unwrap().parse().unwrap(),
                    unit_type: fields.next().unwrap().parse().unwrap(),
                    build_time: fields.next().unwrap().parse().unwrap(),
                    liquid_id: fields.next().unwrap().parse().unwrap(),
                    liquid_rate: fields.next().unwrap().parse().unwrap(),
                    items: fields
                        .map(|field| {
                            let (item, amount) = field.split_once(':').unwrap();
                            (item.parse().unwrap(), amount.parse().unwrap())
                        })
                        .collect(),
                }
            })
            .collect()
    });
    &RECIPES
}

pub(crate) fn unit_factory_recipe(block: i16, config: &[u8]) -> Option<UnitFactoryPlan> {
    let (plan, unit_type) =
        crate::network::wire::tile_config::resolved_unit_factory_plan(block, config)?;
    let recipe = production_recipes().iter().find(|recipe| {
        recipe.block == block && recipe.plan == plan && recipe.unit_type == unit_type
    })?;
    Some(UnitFactoryPlan {
        unit_type,
        requirements: &recipe.items,
        build_time: recipe.build_time,
    })
}

pub(crate) fn unit_factory_item_capacity(block: i16, item: i16) -> i32 {
    production_recipes()
        .iter()
        .filter(|recipe| recipe.block == block && recipe.plan >= 0)
        .flat_map(|recipe| &recipe.items)
        .filter(|(candidate, _)| *candidate == item)
        .map(|(_, amount)| amount.saturating_mul(2))
        .max()
        .unwrap_or(0)
}

/// Shared consumption gate for the power graph and client prediction. The
/// held payload is authoritative; `stored_amount` is only a legacy marker.
pub(crate) fn unit_block_consumption_ready(
    tile: &DynamicTile,
    rules: &WaveRules,
    tick: f32,
) -> bool {
    if !tile.enabled || !rules.activate_unit_factories(tile.team, tick) {
        return false;
    }
    let cost = rules.unit_cost_multiplier.max(0.0)
        * rules.team_rule(tile.team).unit_cost_multiplier.max(0.0);
    let has_items = |items: &[(i16, i32)]| {
        items.iter().all(|(item, amount)| {
            inventory_count(&tile.inventory, *item) >= (*amount as f32 * cost).round() as i32
        })
    };
    if let Some(recipe) = reconstructor_recipe(tile.block) {
        let Some(CarriedPayload::Unit(unit)) = tile.payload.as_deref() else {
            return false;
        };
        return reconstructor_upgrade(tile.block, unit.unit_type).is_some()
            && !rules.unit_banned(unit.unit_type)
            && has_items(recipe.items)
            && (recipe.liquid_rate <= 0.0
                || cost == 0.0
                || stored_liquid_amount(tile, recipe.liquid_id) > 0.0);
    }
    tile.payload.is_none()
        && unit_factory_recipe(tile.block, &tile.config)
            .is_some_and(|plan| !rules.unit_banned(plan.unit_type) && has_items(plan.requirements))
}

pub(crate) fn simulate_unit_factories(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
    power: &std::collections::HashMap<i32, f32>,
) -> bool {
    let keys: Vec<_> = world
        .tiles
        .iter()
        .filter(|tile| matches!(tile.block, 377..=379 | 386..=388))
        .map(|tile| *tile.key())
        .collect();
    let mut changed = false;
    for key in keys {
        let Some(snapshot) = world.tiles.get(&key).map(|tile| tile.clone()) else {
            continue;
        };
        if !snapshot.enabled {
            continue;
        }
        if snapshot.payload.is_some() {
            // Official UnitFactoryBuild.updateTile: `shouldConsume` is false
            // while a payload is held, `progress = 0`, and `moveOutPayload`
            // runs every tick. Completion happens *after* moveOut, so a
            // payload created this tick does not slide until the next tick.
            if let Some(mut factory) = world.tiles.get_mut(&key) {
                factory.production_progress = 0.0;
            }
            changed |= move_out_payload(world, out, key, delta_ticks);
            continue;
        }
        // A configurable factory stays deselected when a ban is lifted.
        // A single-plan fabricator tries plan zero again on each tick.
        let fixed = matches!(snapshot.block, 386..=388);
        let config: &[u8] = if fixed { &[] } else { &snapshot.config };
        let Some(plan) = unit_factory_recipe(snapshot.block, config) else {
            if snapshot.production_progress != 0.0 {
                if let Some(mut factory) = world.tiles.get_mut(&key) {
                    factory.production_progress = 0.0;
                    changed = true;
                }
            }
            continue;
        };
        let rules = world.wave_rules.read();
        if rules.unit_banned(plan.unit_type) {
            if !crate::network::wire::tile_config::factory_plan_deselected(&snapshot.config) {
                if let Some(mut factory) = world.tiles.get_mut(&key) {
                    factory.config = crate::network::wire::tile_config::factory_plan_config(-1);
                    changed = true;
                }
            }
            continue;
        }
        if fixed && crate::network::wire::tile_config::factory_plan_deselected(&snapshot.config) {
            if let Some(mut factory) = world.tiles.get_mut(&key) {
                factory.config.clear();
                changed = true;
            }
        }
        let tick = *world.game_state.simulation_time.read();
        if !rules.activate_unit_factories(snapshot.team, tick) {
            continue;
        }
        // A7: official UnitFactory consumes `Math.round(amount *
        // Rules.unitCost(team))` (ConsumeItems.trigger JAR offsets 23-52;
        // Rules.unitCost offsets 0-16 = unitCostMultiplier * TeamRule
        // .unitCostMultiplier; UnitFactory.lambda$initCapacities$6 wires it
        // as the Consume multiplier).
        let cost_multiplier = rules.unit_cost_multiplier.max(0.0)
            * rules.team_rule(snapshot.team).unit_cost_multiplier;
        let requirements: Vec<(i16, i32)> = plan
            .requirements
            .iter()
            .map(|(item, amount)| {
                (
                    *item,
                    (*amount as f32 * cost_multiplier.max(0.0)).round().max(0.0) as i32,
                )
            })
            .collect();
        if !requirements
            .iter()
            .all(|(item, amount)| inventory_count(&snapshot.inventory, *item) >= *amount)
        {
            continue;
        }
        let efficiency = power.get(&key).copied().unwrap_or(0.0);
        if efficiency <= 0.0 {
            continue;
        }
        // A7: official progress advances by `edelta() *
        // Rules.unitBuildSpeed(team)` (UnitFactory$UnitFactoryBuild.updateTile
        // JAR offsets 93-117; Rules.unitBuildSpeed offsets 0-16 =
        // unitBuildSpeedMultiplier * TeamRule.unitBuildSpeedMultiplier).
        let build_speed_multiplier = rules.unit_build_speed_multiplier.max(0.0)
            * rules.team_rule(snapshot.team).unit_build_speed_multiplier;
        // DashMap: snapshot overdrive before the factory get_mut.
        let time_scale = snapshot.modifiers.time_scale;
        changed = true;
        if let Some(mut factory) = world.tiles.get_mut(&key) {
            factory.production_progress +=
                delta_ticks * time_scale * efficiency * build_speed_multiplier.max(0.0);
            if factory.production_progress >= plan.build_time {
                // Official: `progress %= 1f`, then `payload = new UnitPayload`,
                // `payVector.setZero()`, consume. Cap is checked at dump,
                // not at create (UnitPayload.dump / Units.canCreate).
                factory.production_progress %= 1.0;
                for (item, amount) in &requirements {
                    if *amount <= 0 {
                        continue;
                    }
                    let removed = inventory_remove(&mut factory.inventory, *item, *amount);
                    debug_assert!(removed, "validated unit-factory inputs disappeared");
                }
                factory.payload_accum.clear();
                factory.production_progress =
                    factory.production_progress.clamp(0.0, plan.build_time);
                drop(factory);
                if let Some(unit) = create_unit_for_block(world, &snapshot, plan.unit_type) {
                    if let Some(mut factory) = world.tiles.get_mut(&key) {
                        factory.payload = Some(Box::new(CarriedPayload::Unit(unit)));
                    }
                }
            }
        }
    }
    changed
}

pub(crate) fn create_unit_for_block(
    world: &DynamicWorld,
    factory: &DynamicTile,
    unit_type: i16,
) -> Option<EnemyUnit> {
    let spec = enemy_spec(unit_type)?;
    world.game_state.game_stats.write().units_created += 1;
    let id = world.next_enemy_id.fetch_add(1, Ordering::Relaxed);
    // UnitType.create leaves a new payload at the origin until its first
    // updatePayload. Direct spawns get their release coordinates below.
    let mut unit = EnemyUnit {
        id,
        unit_type,
        entity_class: spec.entity_class,
        team: factory.team,
        x: 0.0,
        y: 0.0,
        health: spec.health,
        rotation: 0.0,
        shield: crate::network::combat::abilities::initial_shield(
            world,
            spec.unit_type,
            factory.team,
        ),
        status_effect: -1,
        status_duration: f32::MAX,
        statuses: Vec::new(),
        velocity_x: 0.0,
        velocity_y: 0.0,
        elevation: 0.0,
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
        authority: crate::network::world::UnitAuthority::DefaultAi,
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
        mech_base_rotation: crate::network::units::steering::initial_base(spec.unit_type),
        ability_runtime: None,
        ability_data: crate::game::unit_types::unit_stats(spec.unit_type).map_or_else(
            Vec::new,
            |stats| {
                stats.initial_abilities(crate::network::combat::unit_health_rule(
                    world,
                    factory.team,
                ))
            },
        ),
        drown_progress: 0.0,
        stored_order: None,
    };
    // P0-01: factory allies are born with their team's default controller
    // (CommandAI for player-commandable teams).
    unit.authority = crate::network::units::default_unit_authority(world, &unit);
    if crate::game::content::unit_movement(unit_type).flying {
        unit.elevation = 1.0;
    }
    if unit_uses_command_ai(Some(world), &unit) {
        unit.stored_order = Some(Box::new(factory_spawn_order(world, factory, &unit)));
    }
    Some(unit)
}

fn factory_spawn_order(world: &DynamicWorld, factory: &DynamicTile, unit: &EnemyUnit) -> UnitOrder {
    let requested =
        configured_unit_command(factory).unwrap_or_else(|| default_unit_command(unit.unit_type));
    let command = if crate::game::unit_types::unit_type_allows_command(unit.unit_type, requested) {
        requested
    } else {
        default_unit_command(unit.unit_type)
    };
    let mut order = fresh_command_order(unit.id, command);
    if let Some(target) = world.building_commands.get(&factory.position) {
        order.target_x = Some(target.target_x);
        order.target_y = Some(target.target_y);
    }
    order
}

fn insert_released_unit(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    factory: &DynamicTile,
    mut unit: EnemyUnit,
) {
    // Old checkpoints kept the order separately. New payloads carry the
    // controller they received on creation, even after a rally edit.
    if let Some(mut order) = unit.stored_order.take() {
        order.unit_id = unit.id;
        world.unit_orders.insert(unit.id, *order);
    } else if !world.unit_orders.contains_key(&unit.id) {
        world
            .unit_orders
            .insert(unit.id, factory_spawn_order(world, factory, &unit));
    }
    world.register_unit_group(unit.id);
    world.enemies.insert(unit.id, unit.clone());
    // dashmap-guard: allow DM900 reason="encode_unit_spawn_payload reads rules and payload fields only; it does not access building_commands"
    if let Ok(payload) = encode_unit_spawn_payload(world, &unit) {
        if let Ok(frame) = frame_generated_packet(UNIT_SPAWN_PACKET_ID, &payload, false) {
            out.broadcast(frame);
        }
    }
}

fn release_held_unit(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    factory: &DynamicTile,
    mut unit: EnemyUnit,
) {
    super::payload::launch_unit_payload(&mut unit);
    insert_released_unit(world, out, factory, unit);
    // Official UnitBlock.dumpPayload: Call.unitBlockSpawn(tile) after a
    // successful dump. TypeIO.writeTile is the packed i32 position.
    if let Ok(frame) = encode_unit_block_spawn_frame(factory.position) {
        out.broadcast(frame);
    }
}

/// Assemblers release into the centre of their assembly area. Keep the
/// clearance check and entity creation on the same geometry; other direct
/// factory spawns retain their existing 20-world-unit offset.
pub(crate) fn factory_unit_spawn_position(factory: &DynamicTile) -> (f32, f32) {
    let (center_x, center_y) = building_center(factory.position, factory.block);
    if matches!(factory.block, 393..=395) {
        // UnitAssembler.getUnitSpawn (160.5): all three vanilla assemblers
        // have areaSize 13, with the block size supplied by content metadata.
        let distance = 8.0 * (13.0 + f32::from(block_size(factory.block))) / 2.0;
        return match factory.rotation % 4 {
            0 => (center_x + distance, center_y),
            1 => (center_x, center_y + distance),
            2 => (center_x - distance, center_y),
            _ => (center_x, center_y - distance),
        };
    }
    let radians = (f32::from(factory.rotation) * 90.0).to_radians();
    (
        center_x + radians.cos() * 20.0,
        center_y + radians.sin() * 20.0,
    )
}

pub(crate) fn spawn_factory_unit(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    factory: &DynamicTile,
    unit_type: i16,
) {
    let Some(mut unit) = create_unit_for_block(world, factory, unit_type) else {
        return;
    };
    (unit.x, unit.y) = factory_unit_spawn_position(factory);
    unit.rotation = f32::from(factory.rotation) * 90.0;
    insert_released_unit(world, out, factory, unit);
}

pub(crate) fn default_unit_command(unit_type: i16) -> u8 {
    crate::game::unit_types::unit_stats(unit_type).map_or(0, |stats| stats.default_command)
}

/// TeamData.unitCap is the rules cap plus the sum of every live core's
/// modifier. Unlike the old port this applies equally to every team.
pub(crate) fn can_create_unit(world: &DynamicWorld, team: u8, unit_type: i16) -> bool {
    // Exact v159.7 Units.canCreate: `!type.useUnitCap ||
    // (countType(type) < getCap(team) && !type.isBanned())`. The short
    // circuit intentionally bypasses both cap and ban checks for types whose
    // canonical UnitType metadata has useUnitCap=false.
    if !crate::game::unit_types::unit_type_use_unit_cap(unit_type) {
        return true;
    }
    let cap = team_unit_cap(world, team);
    // DynamicWorld.enemies is the authoritative collection for simulated
    // non-player units. PlayerCombatState is player lifecycle state (its
    // status adapter reports core Alpha, type 35), not a per-unit TeamData
    // collection used by factory/spawn counts in this server model.
    let count = world
        .enemies
        .iter()
        .map(|unit| count_unit_type_with_payloads(&unit, team, unit_type))
        .sum::<usize>();
    count < usize::try_from(cap.max(0)).unwrap_or(usize::MAX)
        && !world.wave_rules.read().unit_banned(unit_type)
}

pub(crate) fn count_unit_type_with_payloads(unit: &EnemyUnit, team: u8, unit_type: i16) -> usize {
    // Teams.updateTeamStats counts units carried by live units recursively.
    // Building payloads remain outside the count until released.
    usize::from(unit.team == team && unit.unit_type == unit_type)
        + unit
            .payloads
            .iter()
            .map(|payload| match payload {
                CarriedPayload::Unit(carried) => {
                    count_unit_type_with_payloads(carried, team, unit_type)
                }
                CarriedPayload::Build(_) => 0,
            })
            .sum::<usize>()
}

pub(crate) fn core_unit_modifier(block: i16) -> i32 {
    match block {
        339 => 8,
        340 => 16,
        341 => 24,
        342..=344 => 15,
        _ => 0,
    }
}

pub(crate) fn team_unit_cap(world: &DynamicWorld, team: u8) -> i32 {
    if world.sharded_unit_cap == i32::MAX {
        return i32::MAX;
    }
    let rules = world.wave_rules.read();
    if rules.disable_unit_cap {
        return i32::MAX;
    }
    // Official Units.getCap: wave team is uncapped outside PvP.
    if team == rules.wave_team
        && *world.game_state.mode.read() != crate::state::game_state::GameMode::Pvp
    {
        return i32::MAX;
    }
    // Official Units.getCap: `unitCapVariable ? unitCap + team.unitCap : unitCap`.
    // Live cores of THIS team, not a cached load-time total (ASTRA F01).
    if !rules.unit_cap_variable {
        return rules.unit_cap.max(0);
    }
    let own = crate::network::world::team_core_snapshot(world, team)
        .iter()
        .map(|core| core_unit_modifier(core.block))
        .sum::<i32>();
    rules.unit_cap.saturating_add(own).max(0)
}

pub(crate) fn sharded_unit_cap(
    rules: &str,
    buildings: &[crate::engine::world_stream::NetworkBuilding],
) -> i32 {
    let parsed = crate::network::units::parse_wave_rules(rules);
    if parsed.disable_unit_cap {
        return i32::MAX;
    }
    let rule_cap = parsed.unit_cap.max(0);
    if !parsed.unit_cap_variable {
        return rule_cap;
    }
    let core_modifier = buildings
        .iter()
        .filter(|building| building.team == 1)
        .map(|building| match building.block {
            339 => 8,
            340 => 16,
            341 => 24,
            342..=344 => 15,
            _ => 0,
        })
        .sum::<i32>();
    rule_cap.saturating_add(core_modifier).max(0)
}

#[derive(Clone, Copy)]
pub(crate) struct ReconstructorRecipe {
    pub(crate) items: &'static [(i16, i32)],
    /// Consumed liquid id (Liquids.java load order: water 0, slag 1, oil 2,
    /// cryofluid 3, neoplasm 4, arkycite 5, gallium 6, ozone 7, hydrogen 8,
    /// nitrogen 9, cyanogen 10). Negative when the block consumes no liquid.
    pub(crate) liquid_id: i16,
    pub(crate) liquid_rate: f32,
    pub(crate) build_time: f32,
}

pub(crate) fn reconstructor_recipe(block: i16) -> Option<ReconstructorRecipe> {
    let recipe = production_recipes()
        .iter()
        .find(|recipe| recipe.block == block && recipe.plan == -1)?;
    Some(ReconstructorRecipe {
        items: &recipe.items,
        liquid_id: recipe.liquid_id,
        liquid_rate: recipe.liquid_rate,
        build_time: recipe.build_time,
    })
}

pub(crate) fn reconstructor_upgrade(block: i16, input: i16) -> Option<i16> {
    // Erekir refabricator upgrades (Blocks.java v158.1 `upgrades` rows).
    // prime-refabricator carries three upgrade pairs.
    let output = match (block, input) {
        (389, 38) => 39, // stell -> locus
        (390, 49) => 50, // elude -> avert
        (391, 43) => 44, // merui -> cleroi
        (392, 39) => 40, // locus -> precept
        (392, 44) => 45, // cleroi -> anthicus
        (392, 50) => 51, // avert -> obviate
        (380, 5) => 6,
        (380, 0) => 1,
        (380, 10) => 11,
        (380, 15) => 16,
        (380, 20) => 21,
        (380, 25) => 26,
        (380, 30) => 31,
        (381, 16) => 17,
        (381, 1) => 2,
        (381, 21) => 22,
        (381, 26) => 27,
        (381, 6) => 7,
        (381, 11) => 12,
        (381, 31) => 32,
        (382, 17) => 18,
        (382, 12) => 13,
        (382, 2) => 3,
        (382, 27) => 28,
        (382, 22) => 23,
        (382, 7) => 8,
        (382, 32) => 33,
        (383, 18) => 19,
        (383, 13) => 14,
        (383, 3) => 4,
        (383, 28) => 29,
        (383, 23) => 24,
        (383, 8) => 9,
        (383, 33) => 34,
        _ => return None,
    };
    Some(output)
}

pub(crate) fn reconstructor_item_capacity(block: i16, item: i16) -> i32 {
    reconstructor_recipe(block)
        .and_then(|recipe| {
            recipe
                .items
                .iter()
                .find(|(candidate, _)| *candidate == item)
                .map(|(_, amount)| amount.saturating_mul(2))
        })
        .unwrap_or(0)
}

/// Candidate destinations keep an enter order active while the previous
/// cargo clears. Admission is checked separately when the unit arrives.
pub(crate) fn entry_destination(t: &DynamicTile, unit: &EnemyUnit) -> bool {
    t.team == unit.team
        && (matches!(t.block,393..=395|398..=405|417)
            || reconstructor_upgrade(t.block, unit.unit_type).is_some())
}

fn within_entry_range(world: &DynamicWorld, unit: &EnemyUnit, t: &DynamicTile) -> bool {
    let movement = crate::game::content::unit_movement(unit.unit_type);
    if unit.elevation < 0.001
        && !movement.allow_leg_step
        && crate::game::content::building_check_solid(t.block, t.door_open)
    {
        let (x, y) = building_center(t.position, t.block);
        let limit = f32::from(block_size(t.block)) * 8. * 0.7 + movement.hit_size * 0.5;
        let (dx, dy) = (unit.x - x, unit.y - y);
        dx * dx + dy * dy < limit * limit
    } else {
        unit_on_building_footprint(world, unit, t)
    }
}

/// CommandAI checks canControlSelect and the same acceptPayload used by
/// the cargo transport. The active order becomes move before the unit is
/// serialized inside its holder.
pub(crate) fn simulate_unit_payload_entries(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    _delta_ticks: f32,
) -> bool {
    let mut changed = false;
    for id in world.active_unit_ids() {
        let Some(order) = world
            .unit_orders
            .get(&id)
            .filter(|o| o.command == 5)
            .map(|o| o.clone())
        else {
            continue;
        };
        let Some(u) = world.enemies.get(&id).map(|u| u.clone()) else {
            continue;
        };
        changed |= admit(world, out, &order, u);
    }
    changed
}

/// Admission can only consume the entity once the destination accepts the
/// actual passenger. Recheck the building generation when committing.
pub(crate) fn admit(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    order: &UnitOrder,
    mut unit: EnemyUnit,
) -> bool {
    use crate::network::combat::enemy::world_to_tile;
    let id = unit.id;
    let stances = order.stances;
    let pos = if order.target_kind == 1 && order.target_id >= 0 {
        Some(order.target_id)
    } else {
        order
            .target_x
            .zip(order.target_y)
            .map(|(x, y)| (world_to_tile(x) << 16) | (world_to_tile(y) & 0xffff))
    };
    let Some(t) = dynamic_at(world, pos.unwrap_or_else(|| unit_tile_position(&unit))) else {
        return false;
    };
    if !entry_destination(&t, &unit)
        || t.payload.is_some()
        || !unit_allowed_in_payloads(unit.unit_type)
        || unit_spawned_by_core(unit.unit_type)
        || !within_entry_range(world, &unit, &t)
    {
        return false;
    }
    unit.authority = UnitAuthority::Command;
    unit.stored_order = Some(Box::new(UnitOrder {
        unit_id: id,
        stances,
        ..Default::default()
    }));
    let (x, y, angle) = (unit.x, unit.y, unit.rotation);
    let cargo = CarriedPayload::Unit(unit);
    if !front_accepts_payload(world, &t, &t, &cargo) {
        return false;
    }
    let Some(mut live) = world.tiles.get_mut(&t.position).filter(|v| {
        v.identity() == t.identity()
            && v.team == t.team
            && v.block == t.block
            && v.payload.is_none()
    }) else {
        return false;
    };
    live.payload = Some(Box::new(cargo));
    if matches!(live.block, 398..=401) {
        crate::network::buildings::payload_conveyor::receive(
            &mut live,
            None,
            *world.game_state.simulation_time.read(),
        );
    } else {
        initialize_received_unit_payload(&mut live, x, y, angle);
    }
    drop(live);
    if let Ok(frame) = encode_unit_entered_payload_frame(id, t.position) {
        out.broadcast(frame);
    }
    world.enemies.remove(&id);
    world.unregister_unit_group(id);
    crate::network::units::detach_unit_control(world, id);
    true
}

pub(crate) fn encode_unit_entered_payload_frame(
    unit_id: i32,
    position: i32,
) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::Writes;

    let mut payload = Vec::with_capacity(9);
    payload.write_b(2)?; // TypeIO Unit: ordinary synced unit
    payload.write_i(unit_id)?;
    payload.write_i(position)?;
    frame_generated_packet(UNIT_ENTERED_PAYLOAD_PACKET_ID, &payload, false)
}

/// `UnitBlockSpawnCallPacket` (id 146): TypeIO.writeTile — packed i32 position.
/// Official `Call.unitBlockSpawn(tile)` after `UnitBlock.dumpPayload`.
pub(crate) fn encode_unit_block_spawn_frame(position: i32) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::Writes;

    let mut payload = Vec::with_capacity(4);
    payload.write_i(position)?;
    frame_generated_packet(UNIT_BLOCK_SPAWN_PACKET_ID, &payload, false)
}

pub(crate) fn simulate_reconstructors(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
    power: &std::collections::HashMap<i32, f32>,
) -> bool {
    let keys: Vec<_> = world
        .tiles
        .iter()
        .filter(|tile| reconstructor_recipe(tile.block).is_some())
        .map(|tile| *tile.key())
        .collect();
    let mut changed = false;
    for key in keys {
        let Some(snapshot) = world.tiles.get(&key).map(|tile| tile.clone()) else {
            continue;
        };
        let Some(recipe) = reconstructor_recipe(snapshot.block) else {
            continue;
        };
        let Some(CarriedPayload::Unit(held)) = snapshot.payload.as_deref() else {
            continue;
        };
        let rules = world.wave_rules.read();
        let input_type = held.unit_type;
        let time_scale = snapshot.modifiers.time_scale;
        let delta = delta_ticks.max(0.0) * time_scale;
        // acceptPayload checks the output ban at insertion. A payload
        // already in the machine uses hasUpgrade, which checks the input.
        let upgrade = reconstructor_upgrade(snapshot.block, input_type)
            .filter(|_| !rules.unit_banned(input_type));
        let Some(output_type) = upgrade else {
            drop(rules);
            if let Some(mut tile) = world.tiles.get_mut(&key) {
                tile.payload_progress = 0.0;
            }
            changed |= move_out_payload(world, out, key, delta);
            continue;
        };
        let active = snapshot.enabled
            && rules
                .activate_unit_factories(snapshot.team, *world.game_state.simulation_time.read());
        let cost_multiplier = rules.unit_cost_multiplier.max(0.0)
            * rules.team_rule(snapshot.team).unit_cost_multiplier;
        let requirements: Vec<(i16, i32)> = recipe
            .items
            .iter()
            .map(|(item, amount)| {
                (
                    *item,
                    (*amount as f32 * cost_multiplier.max(0.0)).round().max(0.0) as i32,
                )
            })
            .collect();
        let has_items = requirements
            .iter()
            .all(|(item, amount)| inventory_count(&snapshot.inventory, *item) >= *amount);
        let build_speed_multiplier = rules.unit_build_speed_for(snapshot.team).max(0.0);
        drop(rules);
        // Building.updateConsumption first computes all fractions with
        // unit efficiency, then applies the minimum (including power).
        let need = recipe.liquid_rate * delta * cost_multiplier;
        let available = stored_liquid_amount(&snapshot, recipe.liquid_id);
        let liquid_fraction = if need > 0.0 {
            (available / need).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let efficiency = if active && has_items {
            power
                .get(&key)
                .copied()
                .unwrap_or(0.0)
                .clamp(0.0, 1.0)
                .min(liquid_fraction)
        } else {
            0.0
        };
        let edelta = delta * efficiency;
        if let Some(mut reconstructor) = world.tiles.get_mut(&key) {
            changed = true;
            if recipe.liquid_rate > 0.0 {
                reconstructor.payload_progress = efficiency;
                if efficiency > 0.0 {
                    // Consumption precedes updateTile, including the ticks
                    // that move the input from the edge to the centre.
                    let remaining =
                        (available - recipe.liquid_rate * edelta * cost_multiplier).max(0.0);
                    super::liquids::set_crafter_liquid(
                        &mut reconstructor,
                        recipe.liquid_id,
                        remaining,
                    );
                }
            }
            if !apply_move_in(&mut reconstructor, delta) {
                continue;
            }
            reconstructor.production_progress += edelta * build_speed_multiplier;
            if reconstructor.production_progress >= recipe.build_time {
                // Official: replace `payload.unit`, `progress %= 1f`, consume.
                // The upgraded type has no further upgrade, so later ticks
                // take the moveOut branch. Cap is checked at dump.
                reconstructor.production_progress %= 1.0;
                for (item, amount) in &requirements {
                    let removed = inventory_remove(&mut reconstructor.inventory, *item, *amount);
                    debug_assert!(removed, "validated reconstructor inputs disappeared");
                }
                drop(reconstructor);
                if let Some(unit) = create_unit_for_block(world, &snapshot, output_type) {
                    if let Some(mut reconstructor) = world.tiles.get_mut(&key) {
                        reconstructor.payload = Some(Box::new(CarriedPayload::Unit(unit)));
                        reconstructor.stored_amount = i32::from(output_type) + 1;
                    }
                }
            }
        }
    }
    changed
}

pub(crate) fn encode_unit_despawn_frame_legacy(unit_id: i32) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::Writes;

    let mut payload = Vec::with_capacity(5);
    payload.write_b(2)?;
    payload.write_i(unit_id)?;
    frame_generated_packet(UNIT_DESPAWN_PACKET_ID, &payload, false)
}

#[derive(Clone, Copy)]
pub(crate) struct LiquidFactoryRecipe {
    pub(crate) item_inputs: &'static [(i16, i32)],
    pub(crate) item_output: Option<(i16, i32)>,
    pub(crate) liquid_input: (i16, f32),
    pub(crate) liquid_output: Option<(i16, f32)>,
    pub(crate) craft_time: f32,
    pub(crate) item_capacity: i32,
}

pub(crate) fn liquid_factory_recipe(block: i16) -> Option<LiquidFactoryRecipe> {
    match block {
        182 => Some(LiquidFactoryRecipe {
            item_inputs: &[(5, 3)],
            item_output: Some((3, 2)),
            liquid_input: (0, 3.0),
            liquid_output: None,
            craft_time: 30.0,
            item_capacity: 20,
        }),
        186 => Some(LiquidFactoryRecipe {
            item_inputs: &[(6, 2)],
            item_output: Some((10, 1)),
            liquid_input: (2, 15.0),
            liquid_output: None,
            craft_time: 60.0,
            item_capacity: 10,
        }),
        189 => Some(LiquidFactoryRecipe {
            item_inputs: &[(6, 1)],
            item_output: None,
            liquid_input: (0, 24.0),
            liquid_output: Some((3, 24.0)),
            craft_time: 120.0,
            item_capacity: 10,
        }),
        330 => Some(LiquidFactoryRecipe {
            item_inputs: &[],
            item_output: Some((13, 1)),
            // consumeLiquid(water, 18/60) = 0.3/tick continuous * 100t craft.
            liquid_input: (0, (18.0 / 60.0) * 100.0),
            liquid_output: None,
            craft_time: 100.0,
            item_capacity: 10,
        }),
        // Melter: scrap -> slag. Official outputLiquid = 12/60 per tick
        // CONTINUOUS (GenericCrafterBuild.updateTile: handleLiquid(amount*inc)
        // every tick), so the per-craft amount is rate*tick * craftTime =
        // (12/60)*10 = 2.0, not 0.2.
        192 => Some(LiquidFactoryRecipe {
            item_inputs: &[(8, 1)],
            item_output: None,
            liquid_input: (0, 0.0),
            liquid_output: Some((1, (12.0 / 60.0) * 10.0)),
            craft_time: 10.0,
            item_capacity: 10,
        }),
        // Spore press: spore pod -> oil (18/60 per tick * 20t = 6.0 per craft).
        195 => Some(LiquidFactoryRecipe {
            item_inputs: &[(13, 1)],
            item_output: None,
            liquid_input: (0, 0.0),
            liquid_output: Some((2, (18.0 / 60.0) * 20.0)),
            craft_time: 20.0,
            item_capacity: 10,
        }),
        // Coal centrifuge: oil -> coal. consumeLiquid(oil, 0.1) consumes
        // 0.1/tick CONTINUOUS = 0.1*30 = 3.0 per 30-tick craft.
        197 => Some(LiquidFactoryRecipe {
            item_inputs: &[],
            item_output: Some((5, 1)),
            liquid_input: (2, 0.1 * 30.0),
            liquid_output: None,
            craft_time: 30.0,
            item_capacity: 10,
        }),
        // Slag centrifuge: sand + slag -> gallium. consumeLiquid(slag, 40/60)
        // = 40/60 per tick * 120t = 80.0; outputLiquid(gallium, 1/60) =
        // 1/60 per tick * 120t = 2.0.
        211 => Some(LiquidFactoryRecipe {
            item_inputs: &[(4, 1)],
            item_output: None,
            liquid_input: (1, (40.0 / 60.0) * 120.0),
            liquid_output: Some((5, (1.0 / 60.0) * 120.0)),
            craft_time: 120.0,
            item_capacity: 10,
        }),
        // Oil extractor (Fracker): sand + water -> oil. Official pumpAmount
        // 0.25/tick continuous, itemUseTime 60 (1 sand per 60 ticks),
        // consumeLiquid water 0.15. Per-craft (60s): oil 0.25*60 = 15.0,
        // water 0.15*60 = 9.0.
        331 => Some(LiquidFactoryRecipe {
            item_inputs: &[(4, 1)],
            item_output: None,
            liquid_input: (0, 0.15 * 60.0),
            liquid_output: Some((2, 0.25 * 60.0)),
            craft_time: 60.0,
            item_capacity: 10,
        }),
        _ => None,
    }
}

pub(crate) fn simulate_liquid_factories(
    world: &DynamicWorld,
    delta_ticks: f32,
    power: &std::collections::HashMap<i32, f32>,
) -> bool {
    let keys: Vec<_> = world
        .tiles
        .iter()
        .filter(|tile| !is_pump(tile.block) && liquid_factory_recipe(tile.block).is_some())
        .map(|tile| *tile.key())
        .collect();
    let mut changed = false;
    for key in keys {
        let Some(snapshot) = world.tiles.get(&key).map(|tile| tile.clone()) else {
            continue;
        };
        let Some(recipe) = liquid_factory_recipe(snapshot.block) else {
            continue;
        };
        let has_items = recipe
            .item_inputs
            .iter()
            .all(|(item, amount)| inventory_count(&snapshot.inventory, *item) >= *amount);
        let has_liquid = recipe.liquid_input.1 <= 0.0
            || (snapshot.stored_liquid == recipe.liquid_input.0
                && snapshot.liquid_amount + 0.0001 >= recipe.liquid_input.1);
        let output_fits = recipe.item_output.is_none_or(|(item, amount)| {
            inventory_count(&snapshot.inventory, item) <= recipe.item_capacity - amount
        }) && recipe.liquid_output.is_none_or(|(_, amount)| {
            snapshot.output_liquid_amount + amount <= liquid_capacity(snapshot.block).unwrap_or(0.0)
        });
        if !snapshot.enabled || !has_items || !has_liquid || !output_fits {
            if let Some((item, _)) = recipe.item_output {
                changed |= dump_factory_output(world, key, item);
            }
            continue;
        }
        let efficiency = power.get(&key).copied().unwrap_or(1.0);
        if efficiency <= 0.0 {
            continue;
        }
        let boost = attribute_crafter_boost(world, snapshot.block, snapshot.position);
        let time_scale = snapshot.modifiers.time_scale;
        let crafted = if let Some(mut factory) = world.tiles.get_mut(&key) {
            factory.production_progress += delta_ticks * time_scale * efficiency * boost;
            if factory.production_progress >= recipe.craft_time {
                factory.production_progress %= recipe.craft_time;
                for (item, amount) in recipe.item_inputs {
                    let removed = inventory_remove(&mut factory.inventory, *item, *amount);
                    debug_assert!(removed);
                }
                factory.liquid_amount = (factory.liquid_amount - recipe.liquid_input.1).max(0.0);
                if factory.liquid_amount <= 0.0001 {
                    factory.liquid_amount = 0.0;
                    factory.stored_liquid = -1;
                }
                if let Some((item, amount)) = recipe.item_output {
                    inventory_add(&mut factory.inventory, item, amount);
                }
                if let Some((_, amount)) = recipe.liquid_output {
                    factory.output_liquid_amount += amount;
                }
                true
            } else {
                false
            }
        } else {
            false
        };
        changed = true;
        if crafted {
            if let Some((item, _)) = recipe.item_output {
                changed |= dump_factory_output(world, key, item);
            }
        }
    }
    changed
}

pub(crate) fn dump_factory_output(world: &DynamicWorld, key: i32, item: i16) -> bool {
    let Some(factory) = world.tiles.get(&key).map(|tile| tile.clone()) else {
        return false;
    };
    if inventory_count(&factory.inventory, item) <= 0 {
        return false;
    }
    let mut targets = Vec::new();
    for position in &factory.occupied {
        for rotation in 0..4 {
            let target = offset_position(*position, rotation);
            if !factory.occupied.contains(&target) && !targets.contains(&target) {
                targets.push(target);
            }
        }
    }
    if !targets
        .into_iter()
        .any(|target| accept_logistics_item_from(world, target, item, Some(key), 0))
    {
        return false;
    }
    world
        .tiles
        .get_mut(&key)
        .is_some_and(|mut tile| inventory_remove(&mut tile.inventory, item, 1))
}
