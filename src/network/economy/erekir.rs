//! Erekir domain: ducts, heat network, beam drills, turrets, assemblers and
//! crafters. The economy facade re-exports through crate::network::economy::*.

use crate::network::buildings::snapshot::*;
use crate::network::economy::items_for_team;
use crate::network::economy::spec::{
    accept_logistics_item_from, inventory_add, inventory_count, inventory_remove, inventory_total,
    offset_position,
};
use crate::network::units::*;
use crate::network::world::*;
use dashmap::DashMap;

use super::*;

pub(crate) fn is_erekir_duct_block(block: i16) -> bool {
    matches!(block, 272..=278 | 280)
}

pub(crate) fn is_erekir_conveyor_block(block: i16) -> bool {
    matches!(block, 257 | 258 | 259 | 260 | 262 | 263 | 266 | 267 | 279)
}

pub(crate) fn duct_speed(block: i16) -> f32 {
    crate::game::building::transport(block)
        .filter(|s| s.speed > 0.)
        .map_or(4., |s| s.speed)
}

pub(crate) fn erekir_offset_by(position: i32, rotation: u8, amount: i32) -> i32 {
    let x = (position >> 16) as i16 as i32;
    let y = position as i16 as i32;
    let (dx, dy) = match rotation % 4 {
        0 => (amount, 0),
        1 => (0, amount),
        2 => (-amount, 0),
        _ => (0, -amount),
    };
    ((x + dx) << 16) | ((y + dy) & 0xffff)
}

/// Official accept rules of the Erekir duct family (Duct.acceptItem,
/// DuctRouter.acceptItem, OverflowDuct.acceptItem, DuctBridge.acceptItem,
/// StackConveyor.acceptItem, StackRouter.acceptItem).
pub(crate) fn duct_accept_item(
    world: &DynamicWorld,
    position: i32,
    item: i16,
    source: i32,
) -> bool {
    let Some(snapshot) = world.tiles.get(&position).map(|tile| tile.value().clone()) else {
        return false;
    };
    if matches!(snapshot.block, 259 | 279) {
        return crate::network::buildings::stack::accepts(world, &snapshot, item, source);
    }
    crate::network::buildings::duct::admission(world, &snapshot, item, source).is_some()
}

pub(crate) fn deliver_item_to(world: &DynamicWorld, target: i32, item: i16, source: i32) -> bool {
    accept_logistics_item_from(world, target, item, Some(source), 0)
}

pub(crate) fn simulate_erekir_ducts(
    world: &DynamicWorld,
    delta_ticks: f32,
    power: &std::collections::HashMap<i32, f32>,
) -> bool {
    use crate::network::buildings::{duct, stack};
    let mut order: Vec<_> = world
        .tiles
        .iter()
        .filter(|t| is_erekir_duct_block(t.block) || stack::is_stack(t.block))
        .map(|t| (t.generation, *t.key()))
        .collect();
    order.sort_unstable();
    let mut changed = false;
    for (_, key) in order {
        let Some(current) = world.tiles.get(&key).map(|t| t.clone()) else {
            continue;
        };
        if stack::is_stack(current.block) {
            changed |= stack::advance(
                world,
                &current,
                delta_ticks,
                power.get(&key).copied().unwrap_or(1.),
            );
        } else if is_erekir_duct_block(current.block) {
            changed |= duct::advance(
                world,
                &current,
                delta_ticks,
                power.get(&key).copied().unwrap_or(0.),
            );
        }
    }
    changed
}

#[derive(Clone, Copy)]
pub(crate) struct ErekirDrillSpec {
    pub(crate) tier: u8,
    pub(crate) drill_time: f32,
    pub(crate) size: u8,
    pub(crate) range: u8,
    pub(crate) item_capacity: i32,
    pub(crate) booster_liquid: i16,
    pub(crate) booster_rate: f32,
    pub(crate) hydrogen_rate: f32,
}

pub(crate) fn erekir_drill_spec(block: i16) -> Option<ErekirDrillSpec> {
    match block {
        335 => Some(ErekirDrillSpec {
            tier: 3,
            drill_time: 160.0,
            size: 2,
            range: 5,
            item_capacity: 10,
            booster_liquid: 8, // hydrogen
            booster_rate: 0.25 / 60.0,
            hydrogen_rate: 0.0,
        }),
        336 => Some(ErekirDrillSpec {
            tier: 5,
            drill_time: 100.0,
            size: 3,
            range: 6,
            item_capacity: 20,
            booster_liquid: 9, // nitrogen
            booster_rate: 3.0 / 60.0,
            hydrogen_rate: 0.5 / 60.0,
        }),
        _ => None,
    }
}

/// Tile.wallDrop reads the solid block and its overlay, never the floor.
pub(crate) fn wall_ore_drop(world: &DynamicWorld, position: i32) -> Option<(i16, u8)> {
    let x = position >> 16;
    let y = position as i16 as i32;
    if x < 0 || y < 0 || x >= world.width || y >= world.height {
        return None;
    }
    let block = crate::network::buildings::construction::effective_block(world, position);
    crate::game::content::wall_drop(block, crate::network::combat::overlay_at_tile(world, x, y))
}

/// Start one ray per edge tile immediately outside the building. Even
/// footprints extend one extra tile in the positive X and Y directions.
pub(crate) fn beam_drill_facing(
    world: &DynamicWorld,
    snapshot: &DynamicTile,
    spec: &ErekirDrillSpec,
) -> Vec<(i32, i16)> {
    let mut facing = Vec::new();
    let size = i32::from(spec.size);
    let corner = (size - 1) / 2;
    let cx = (snapshot.position >> 16) - corner;
    let cy = i32::from(snapshot.position as i16) - corner;
    for lane in 0..size {
        let (x, y, dx, dy) = match snapshot.rotation % 4 {
            0 => (cx + size, cy + lane, 1, 0),
            1 => (cx + lane, cy + size, 0, 1),
            2 => (cx - 1, cy + lane, -1, 0),
            _ => (cx + lane, cy - 1, 0, -1),
        };
        for step in 0..i32::from(spec.range) {
            let (x, y) = (x + dx * step, y + dy * step);
            if x < 0 || y < 0 || x >= world.width || y >= world.height {
                break;
            }
            let position = (x << 16) | y;
            let block = crate::network::buildings::construction::effective_block(world, position);
            if !crate::game::content::block_navigation(block).solid {
                continue;
            }
            if let Some((item, hardness)) = wall_ore_drop(world, position) {
                if hardness <= spec.tier {
                    facing.push((position, item));
                }
            }
            break;
        }
    }
    facing
}

pub(crate) fn simulate_erekir_drills(
    world: &DynamicWorld,
    delta_ticks: f32,
    power: &std::collections::HashMap<i32, f32>,
) -> bool {
    let keys: Vec<_> = world
        .tiles
        .iter()
        .filter(|tile| erekir_drill_spec(tile.block).is_some())
        .map(|tile| *tile.key())
        .collect();
    let mut changed = false;
    for key in keys {
        let Some(snapshot) = world.tiles.get(&key).map(|tile| tile.clone()) else {
            continue;
        };
        let Some(spec) = erekir_drill_spec(snapshot.block) else {
            continue;
        };
        let facing = beam_drill_facing(world, &snapshot, &spec);
        let scale = snapshot.modifiers.time_scale;
        let delta = delta_ticks.max(0.0) * scale;
        let active = snapshot.enabled
            && !facing.is_empty()
            && inventory_total(&snapshot.inventory) < spec.item_capacity;
        let efficiency = if active {
            power.get(&key).copied().unwrap_or(0.0).clamp(0.0, 1.0).min(
                continuous_liquid_efficiency(&snapshot, 8, spec.hydrogen_rate, delta),
            )
        } else {
            0.0
        };
        let optional = efficiency.min(continuous_liquid_efficiency(
            &snapshot,
            spec.booster_liquid,
            spec.booster_rate,
            delta,
        ));
        let work = delta * efficiency;
        let mut completed = false;
        if let Some(mut drill) = world.tiles.get_mut(&key) {
            let old = drill.production_progress;
            let step = delta_ticks.max(0.0) / 60.0;
            drill.production_progress = if work > 0.0 {
                (old + step).min(1.0)
            } else {
                (old - step).max(0.0)
            };
            changed |= drill.production_progress != old;
            if work > 0.0 {
                // Both consumers remove their own rate times edelta. Only
                // the optional consumer determines the extra production.
                for (id, rate) in [
                    (8, spec.hydrogen_rate),
                    (spec.booster_liquid, spec.booster_rate),
                ] {
                    let stored = stored_liquid_amount(&snapshot, id);
                    if rate > 0.0 && stored > 0.0 {
                        super::liquids::set_crafter_liquid(
                            &mut drill,
                            id,
                            (stored - work * rate).max(0.0),
                        );
                    }
                }
                drill.transport_progress += work * (1.0 + 1.5 * optional);
                changed = true;
                if drill.transport_progress >= spec.drill_time {
                    drill.transport_progress %= spec.drill_time;
                    for (_, item) in &facing {
                        if inventory_total(&drill.inventory) >= spec.item_capacity {
                            break;
                        }
                        inventory_add(&mut drill.inventory, *item, 1);
                        completed = true;
                    }
                }
            }
        }
        if completed || !snapshot.inventory.is_empty() {
            changed |= dump_erekir_drill(world, key);
        }
    }
    changed
}

/// Dump one mined item to an adjacent duct first, then to any acceptor
/// (BeamDrillBuild.dump / DrillBuild.dump).
pub(crate) fn dump_erekir_drill(world: &DynamicWorld, key: i32) -> bool {
    let Some(drill) = world.tiles.get(&key).map(|tile| tile.clone()) else {
        return false;
    };
    if drill.inventory.is_empty() {
        return false;
    }
    let item = drill.inventory[0].0;
    for position in &drill.occupied {
        for rotation in 0..4 {
            let target = offset_position(*position, rotation);
            if drill.occupied.contains(&target) {
                continue;
            }
            if deliver_item_to(world, target, item, key) {
                if let Some(mut live) = world.tiles.get_mut(&key) {
                    inventory_remove(&mut live.inventory, item, 1);
                }
                return true;
            }
        }
    }
    false
}

// ===========================================================================
pub(crate) fn is_erekir_turret_block(block: i16) -> bool {
    matches!(block, 367..=376)
}

/// Official UnitAssembler (Blocks.java v160.5): assembles a large unit from a
/// plan (AssemblerUnitPlan) while perimeter UnitAssemblerModule(396) blocks
/// provide the tier. Plans (block -> tier 0 / tier 1):
///   393 tank-assembler: vanquish(41) 50s | conquer(42) 180s
///   394 ship-assembler: quell(52) 60s   | disrupt(54) 180s
///   395 mech-assembler: tecta(47) 70s   | collaris(48) 180s
/// Payload and liquid requirements follow the official consumers: the plan's
/// PayloadStacks must be LOADED into the build (BuildingComp.getPayloads,
/// ConsumePayloadDynamic) and tier >= 1 additionally drains cyanogen from the
/// build's own LiquidModule per tick (ConsumeLiquidsDynamic.update). No team
/// core items are involved (plan().itemReq is null for all vanilla plans).
pub(crate) fn simulate_erekir_assemblers(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
    power: &std::collections::HashMap<i32, f32>,
) -> bool {
    let keys: Vec<_> = world
        .tiles
        .iter()
        .filter(|tile| matches!(tile.block, 393..=395))
        .map(|tile| *tile.key())
        .collect();
    let mut changed = simulate_assembler_module_payloads(world, delta_ticks, power);
    for key in keys {
        let Some(mut snapshot) = world.tiles.get(&key).map(|tile| tile.clone()) else {
            continue;
        };
        // PayloadBlock.moveInPayload runs independently of production
        // efficiency. Once centred, UnitAssembler deposits the one received
        // payload into its local stack store if the output area is clear.
        if snapshot.payload.is_some() {
            let occupied = assembler_output_occupied(world, &snapshot);
            if let Some(mut assembler) = world.tiles.get_mut(&key) {
                if super::factories::apply_move_in(&mut assembler, delta_ticks.max(0.0))
                    && !occupied
                {
                    if let Some(payload) = assembler.payload.take() {
                        let content = match *payload {
                            CarriedPayload::Unit(unit) => unit.unit_type,
                            CarriedPayload::Build(build) => build.tile.block,
                        };
                        inventory_add(&mut assembler.payload_inventory, content, 1);
                    }
                }
            }
            changed = true;
            snapshot = world.tiles.get(&key).unwrap().clone();
        }
        // Official UnitAssemblerBuild (UnitAssembler.java:315-390): currentTier
        // starts at 0 and the base (tier 0) plan is buildable WITHOUT any
        // module; correctly positioned modules RAISE the effective plan tier
        // (checkTier/plan). plan() clamps to the last plan, so tier 2+ behaves
        // as tier 1 for the two-plan tank/ship/mech assemblers.
        let tier = assembler_tier(world, &snapshot).min(1);
        let Some((unit_type, build_time, payload_reqs)) = assembler_plan(snapshot.block, tier)
        else {
            continue;
        };
        let efficiency = power.get(&key).copied().unwrap_or(0.0);
        if efficiency <= 0.0 || !snapshot.enabled {
            continue;
        }
        let team = snapshot.team;
        let cost_multiplier = assembler_cost_multiplier(world, team);
        let payload_reqs: Vec<_> = payload_reqs
            .iter()
            .map(|(content, amount)| (*content, (*amount as f32 * cost_multiplier).round() as i32))
            .collect();
        // Official updateTile gates assembly on Units.canCreate(team,
        // plan.unit): the team unit cap / ban applies to assemblers too.
        if !crate::network::economy::can_create_unit(world, team, unit_type) {
            continue;
        }
        // ConsumePayloadDynamic.efficiency (UnitAssembler.java init()):
        // the required payload stacks must be present in this build. Core
        // items are not a substitute for delivered unit/building payloads.
        let payloads_cover = |snapshot_payloads: &[(i16, i32)]| {
            payload_reqs.iter().all(|(content, amount)| {
                snapshot_payloads
                    .iter()
                    .filter(|(id, n)| id == content && *n > 0)
                    .map(|(_, n)| *n)
                    .sum::<i32>()
                    >= *amount
            })
        };
        if !payloads_cover(&snapshot.payload_inventory) {
            continue;
        }
        // Blocks.java consumeLiquid(cyanogen, 9f/60f | 12f/60f) is an
        // UNCONDITIONAL block consumer for every plan/tier
        // (ConsumeLiquid.efficiency returns 0 without it, so updateTile never
        // accumulates progress): stack.amount * edelta per tick.
        let liquid_rate = assembler_cyanogen_per_tick(snapshot.block) * cost_multiplier;
        // Consumption efficiency is the minimum of the power and liquid
        // consumers. A partial cyanogen supply must reduce progress too.
        let efficiency = efficiency.min(continuous_liquid_efficiency(
            &snapshot,
            CYANOGEN_LIQUID,
            liquid_rate,
            delta_ticks.max(0.0),
        ));
        if efficiency <= 0.0 {
            continue;
        }
        let cyanogen_cost =
            (delta_ticks.max(0.0) * efficiency * liquid_rate).min(snapshot.liquid_amount);
        // Official updateTile only progresses while the spawn area is free
        // (!wasOccupied, UnitAssembler.checkSolid): any grounded unit parked
        // on the spawn point stalls assembly until it moves away.
        if assembler_output_occupied(world, &snapshot) {
            continue;
        }
        let build_speed = world.wave_rules.read().unit_build_speed_for(team).max(0.0);
        let drone_fraction = super::repair::assembler_positioned_drone_fraction(world, &snapshot);
        let completed = if let Some(mut asm) = world.tiles.get_mut(&key) {
            // ConsumeLiquidsDynamic.update drains cyanogen every tick the
            // build is assembling, before progress accumulates.
            asm.liquid_amount -= cyanogen_cost;
            if asm.liquid_amount <= 0.0001 {
                asm.liquid_amount = 0.0;
            }
            asm.production_progress +=
                delta_ticks.max(0.0) * efficiency * build_speed * drone_fraction;
            if asm.production_progress >= build_time {
                asm.production_progress %= build_time;
                // spawned() -> consume() -> ConsumePayloadDynamic.trigger:
                // the full payload stacks leave the build at completion.
                for (content, amount) in payload_reqs.iter() {
                    let mut left = *amount;
                    for entry in asm.payload_inventory.iter_mut() {
                        if entry.0 == *content && left > 0 {
                            let take = left.min(entry.1.max(0));
                            entry.1 -= take;
                            left -= take;
                        }
                    }
                }
                asm.payload_inventory.retain(|(_, n)| *n > 0);
                true
            } else {
                false
            }
        } else {
            false
        };
        if completed {
            // Spawn the assembled unit in front of the assembler.
            if let Some(tile) = world.tiles.get(&key).map(|t| t.clone()) {
                spawn_factory_unit(world, out, &tile, unit_type);
            }
            changed = true;
        }
    }
    changed
}

fn assembler_cost_multiplier(world: &DynamicWorld, team: u8) -> f32 {
    let rules = world.wave_rules.read();
    (rules.unit_cost_multiplier * rules.team_rule(team).unit_cost_multiplier).max(0.0)
}

/// UnitAssembler.acceptPayload uses the selected plan's typed payload
/// requirements and its local stack count, with the team's unit-cost scale.
pub(crate) fn assembler_accepts_payload(
    world: &DynamicWorld,
    assembler: &DynamicTile,
    payload: &CarriedPayload,
) -> bool {
    assembler_accepts_payload_from(world, assembler, payload, false)
}

fn assembler_accepts_payload_from(
    world: &DynamicWorld,
    assembler: &DynamicTile,
    payload: &CarriedPayload,
    from_module: bool,
) -> bool {
    if assembler.payload.is_some() && !from_module {
        return false;
    }
    let Some((_, _, requirements)) =
        assembler_plan(assembler.block, assembler_tier(world, assembler).min(1))
    else {
        return false;
    };
    let (content, expected) = match payload {
        CarriedPayload::Unit(unit) => (unit.unit_type, requirements.first()),
        CarriedPayload::Build(build) => (build.tile.block, requirements.get(1)),
    };
    let pending = i32::from(
        from_module
            && assembler
                .payload
                .as_deref()
                .is_some_and(|held| match (held, payload) {
                    (CarriedPayload::Unit(a), CarriedPayload::Unit(b)) => {
                        a.unit_type == b.unit_type
                    }
                    (CarriedPayload::Build(a), CarriedPayload::Build(b)) => {
                        a.tile.block == b.tile.block
                    }
                    _ => false,
                }),
    );
    expected.is_some_and(|(required, amount)| {
        content == *required
            && inventory_count(&assembler.payload_inventory, content)
                < (*amount as f32 * assembler_cost_multiplier(world, assembler.team)).round() as i32
                    - pending
    })
}

pub(crate) fn assembler_for_module(
    world: &DynamicWorld,
    module: &DynamicTile,
) -> Option<DynamicTile> {
    world
        .tiles
        .iter()
        .filter(|assembler| {
            matches!(assembler.block, 393..=395)
                && assembler.team == module.team
                && assembler_module_fits(assembler, module)
        })
        .map(|assembler| assembler.clone())
        .min_by_key(|assembler| assembler.position)
}

pub(crate) fn assembler_module_accepts_payload(
    world: &DynamicWorld,
    module: &DynamicTile,
    payload: &CarriedPayload,
) -> bool {
    module.payload.is_none()
        && assembler_for_module(world, module).is_some_and(|assembler| {
            assembler_accepts_payload_from(world, &assembler, payload, true)
        })
}

fn simulate_assembler_module_payloads(
    world: &DynamicWorld,
    delta_ticks: f32,
    power: &std::collections::HashMap<i32, f32>,
) -> bool {
    let modules: Vec<_> = world
        .tiles
        .iter()
        .filter(|tile| tile.block == 396 && tile.payload.is_some())
        .map(|tile| tile.clone())
        .collect();
    let mut changed = false;
    for module in modules {
        let arrived = world
            .tiles
            .get_mut(&module.position)
            .is_some_and(|mut tile| {
                super::factories::apply_move_in(&mut tile, delta_ticks.max(0.0))
            });
        changed = true;
        if !arrived || !module.enabled || power.get(&module.position).copied().unwrap_or(0.0) <= 0.0
        {
            continue;
        }
        let Some(assembler) = assembler_for_module(world, &module) else {
            continue;
        };
        let Some(payload) = module.payload.as_deref() else {
            continue;
        };
        if assembler_output_occupied(world, &assembler)
            || !assembler_accepts_payload_from(world, &assembler, payload, true)
        {
            continue;
        }
        let Some(payload) = world
            .tiles
            .get_mut(&module.position)
            .and_then(|mut tile| tile.payload.take())
        else {
            continue;
        };
        let content = match payload.as_ref() {
            CarriedPayload::Unit(unit) => unit.unit_type,
            CarriedPayload::Build(build) => build.tile.block,
        };
        if let Some(mut tile) = world.tiles.get_mut(&assembler.position) {
            inventory_add(&mut tile.payload_inventory, content, 1);
        } else if let Some(mut tile) = world.tiles.get_mut(&module.position) {
            tile.payload = Some(payload);
        }
    }
    changed
}

/// UnitAssembler.checkSolid (160.5): ground outputs check solid tiles over
/// their hit-size square, then all outputs check compatible unit layers in
/// a 1.4 * hit-size square. Core-spawned units never obstruct assembly.
pub(crate) fn assembler_output_occupied(world: &DynamicWorld, assembler: &DynamicTile) -> bool {
    let (spawn_x, spawn_y) = super::factories::factory_unit_spawn_position(assembler);
    let tier = assembler_tier(world, assembler).min(1);
    let Some((output_type, _, _)) = assembler_plan(assembler.block, tier) else {
        return false;
    };
    let output = crate::game::content::unit_movement(output_type);
    if !output.flying {
        let half = output.hit_size / 2.0;
        let min_x = ((spawn_x - half - 4.0) / 8.0).floor() as i32;
        let max_x = ((spawn_x + half + 4.0) / 8.0).ceil() as i32;
        let min_y = ((spawn_y - half - 4.0) / 8.0).floor() as i32;
        let max_y = ((spawn_y + half + 4.0) / 8.0).ceil() as i32;
        for x in min_x..=max_x {
            for y in min_y..=max_y {
                // Rect.overlaps excludes edges that merely touch.
                if (x as f32 * 8.0 - spawn_x).abs() >= half + 4.0
                    || (y as f32 * 8.0 - spawn_y).abs() >= half + 4.0
                {
                    continue;
                }
                let Some(index) = crate::network::combat::enemy::navigation_index(world, x, y)
                else {
                    return true;
                };
                let floor = crate::network::combat::floor_at_tile(world, x, y);
                if crate::game::content::block_navigation(floor).solid {
                    return true;
                }
                let position = (x << 16) | (y as u16 as i32);
                let solid = if let Some(tile) = dynamic_at(world, position) {
                    crate::game::content::building_check_solid(tile.block, tile.door_open)
                } else {
                    let block = crate::network::combat::enemy::base_building_at(world, position)
                        .map(|tile| tile.block)
                        .unwrap_or(world.base_blocks[index]);
                    crate::game::content::building_check_solid(block, false)
                };
                if solid {
                    return true;
                }
            }
        }
    }
    world.enemies.iter().any(|unit| {
        if unit.health <= 0.0 || unit_spawned_by_core(unit.unit_type) {
            return false;
        }
        let other = crate::game::content::unit_movement(unit.unit_type);
        let same_layer = (output.allow_leg_step && other.allow_leg_step)
            || (output.flying && unit.elevation >= 0.09)
            || (!output.flying && unit_is_grounded(unit.elevation));
        // Units.anyEntities intersects Unit.hitboxTile, whose width is
        // min(hitSize * .66, 7.8), not the full combat hit box.
        let half = (output.hit_size * 1.4 + (other.hit_size * 0.66).min(7.8)) / 2.0;
        same_layer && (unit.x - spawn_x).abs() < half && (unit.y - spawn_y).abs() < half
    })
}

/// UnitAssembler plan table (Blocks.java v158.1). `tier` 0 is the default.
/// Payload requirements are the official PayloadStack.list contents; content
/// ids follow unit_weapons.tsv (units) and block_names.tsv (wall payloads).
/// Vanilla plans carry NO itemReq — the core inventory never feeds an
/// assembler. (unit_type, build_time_ticks, payload_requirements).
pub(crate) type AssemblerPlan = (i16, f32, &'static [(i16, i32)]);

pub(crate) fn assembler_plan(block: i16, tier: usize) -> Option<AssemblerPlan> {
    match (block, tier) {
        // tank-assembler: vanquish (41) 50s = stell(38)x4 + tungsten-wall-large
        // (238)x10; conquer (42) 180s = locus(39)x6 + carbide-wall-large
        // (243)x20 (Blocks.java v158.1 PayloadStack.list).
        (393, 0) => Some((41, 60.0 * 50.0, &[(38, 4), (238, 10)])),
        (393, 1) => Some((42, 60.0 * 180.0, &[(39, 6), (243, 20)])),
        // ship-assembler: quell (52) 60s = elude(49)x4 + beryllium-wall-large
        // (236)x12; disrupt (54) 180s = avert(50)x6 + carbide-wall-large x20.
        (394, 0) => Some((52, 60.0 * 60.0, &[(49, 4), (236, 12)])),
        (394, 1) => Some((54, 60.0 * 180.0, &[(50, 6), (243, 20)])),
        // mech-assembler: tecta (47) 70s = merui(43)x5 + tungsten-wall-large
        // x12; collaris (48) 180s = cleroi(44)x6 + carbide-wall-large x20.
        (395, 0) => Some((47, 60.0 * 70.0, &[(43, 5), (238, 12)])),
        (395, 1) => Some((48, 60.0 * 180.0, &[(44, 6), (243, 20)])),
        _ => None,
    }
}

/// Official per-tick cyanogen drain of each assembler (Blocks.java v158.1
/// consumeLiquid amounts; ConsumeLiquidsDynamic.update consumes
/// stack.amount * edelta per tick while assembling).
pub(crate) fn assembler_cyanogen_per_tick(block: i16) -> f32 {
    match block {
        // tankAssembler: 9/60; shipAssembler / mechAssembler: 12/60.
        393 => 9.0 / 60.0,
        _ => 12.0 / 60.0,
    }
}

/// UnitAssemblerModule tier (UnitAssemblerModule.java:21-24:
/// `public int tier = 1;` — vanilla has only the basic-assembler-module).
pub(crate) fn module_tier(block: i16) -> usize {
    if block == 396 {
        1
    } else {
        0
    }
}

/// UnitAssembler.moduleFits (160.5): a module faces the assembly area and
/// its front cell lies on the inner perimeter, not next to the assembler.
fn assembler_module_fits(assembler: &DynamicTile, module: &DynamicTile) -> bool {
    let (spawn_x, spawn_y) = super::factories::factory_unit_spawn_position(assembler);
    let (x, y) = building_center(module.position, module.block);
    let dx = spawn_x - x;
    let dy = spawn_y - y;
    let facing = if dx.abs() > dy.abs() {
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
    if facing != Some(module.rotation % 4) {
        return false;
    }
    let front_distance = (f32::from(crate::game::content::block_size(module.block)) + 1.0) * 4.0;
    let (front_x, front_y) = match module.rotation % 4 {
        0 => (x + front_distance, y),
        1 => (x, y + front_distance),
        2 => (x - front_distance, y),
        _ => (x, y - front_distance),
    };
    let distance = (front_x - spawn_x).abs().max((front_y - spawn_y).abs());
    (distance - 48.0).abs() <= 0.000_001
}

/// Effective UnitAssembler plan tier, mirroring
/// UnitAssembler.UnitAssemblerBuild.checkTier() (UnitAssembler.java:315-390):
/// `currentTier` starts at 0 (the base plan needs NO module) and fitting
/// modules raise it only when a module's tier equals the running max or
/// max + 1 (sorted ascending; a tier gap stops the chain, matching the
/// official loop). All vanilla modules are tier 1, so one fitting module
/// yields tier 1.
pub(crate) fn assembler_tier(world: &DynamicWorld, assembler: &DynamicTile) -> usize {
    let mut module_tiers: Vec<usize> = world
        .tiles
        .iter()
        .filter(|tile| {
            let t = tile.value();
            t.block == 396 && t.team == assembler.team && assembler_module_fits(assembler, t)
        })
        .map(|tile| module_tier(tile.block))
        .collect();
    module_tiers.sort_unstable();
    let mut max = 0usize;
    for tier in module_tiers {
        if tier == max || tier == max + 1 {
            max = tier;
        } else {
            break;
        }
    }
    max
}

/// The silicon arc furnace and electrolyzer do not need a heat input.
pub(crate) fn simulate_erekir_crafters(
    w: &DynamicWorld,
    dt: f32,
    power: &std::collections::HashMap<i32, f32>,
) -> bool {
    super::crafting::run(w, dt, power, |block| matches!(block, 199 | 200))
}
