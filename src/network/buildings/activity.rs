//! Empty conveyors and conduits leave Groups.build after a second. The
//! building remains present in the tile map and can still accept input.
use crate::network::{
    economy::{generators, heat, is_conduit, is_plain_conveyor, liquids, sample_consumption},
    world::{DynamicTile, DynamicWorld},
};

fn empty_belt(t: &DynamicTile) -> bool {
    t.conveyor_items.is_empty()
        && (t.stored_item < 0 || t.stored_amount <= 0)
        && !t.inventory.iter().any(|&(_, n)| n > 0)
}

pub(crate) fn idle(t: &DynamicTile) -> Option<bool> {
    if is_plain_conveyor(t.block) {
        // An overdriven conveyor stays active even when empty. A disabled
        // conveyor still receives updateTile, unlike a disabled conduit.
        Some((t.modifiers.time_scale - 1.).abs() < 0.000001 && empty_belt(t))
    } else if is_conduit(t.block) && t.enabled {
        Some(t.liquid_amount <= 0.0001)
    } else {
        None
    }
}

pub(super) fn neighbors(w: &DynamicWorld, pos: i32, block: i16, team: Option<u8>) {
    if !w.game_state.extras.buildings.lock().has_idle() {
        return;
    }
    let mut nearby = Vec::new();
    for (dx, dy) in super::router::edge_offsets(block) {
        let x = (pos >> 16) + dx;
        let y = i32::from(pos as i16) + dy;
        if !(0..w.width).contains(&x) || !(0..w.height).contains(&y) {
            continue;
        }
        // The only blocks that sleep are one tile wide.
        let p = (x << 16) | y;
        if let Some(t) = w.tiles.get(&p).filter(|t| {
            team.is_none_or(|n| t.team == n) && (is_plain_conveyor(t.block) || is_conduit(t.block))
        }) {
            nearby.push((p, t.generation));
        }
    }
    if !nearby.is_empty() {
        let mut group = w.game_state.extras.buildings.lock();
        for (key, age) in nearby {
            group.wake(key, age);
        }
    }
}

/// Walk the live building group in placement order. Updates can wake
/// downstream blocks and append them to this tick's work. Never hold
/// the group mutex or a tile guard across a callback.
pub(crate) fn advance(
    w: &DynamicWorld,
    delta: f32,
    include: impl Fn(i16) -> bool,
    update: impl FnMut(DynamicTile) -> bool,
) -> bool {
    walk(
        w,
        delta,
        Pass::Isolated,
        |_, _, block| include(block),
        update,
    )
}

enum Pass<'a> {
    Isolated,
    Live(&'a std::collections::HashMap<i32, f32>),
}

fn walk(
    w: &DynamicWorld,
    delta: f32,
    pass: Pass<'_>,
    include: impl Fn(i32, u64, i16) -> bool,
    mut update: impl FnMut(DynamicTile) -> bool,
) -> bool {
    use crate::game::content::block_stats;
    use std::collections::HashMap;
    let group = &w.game_state.extras.buildings;
    let now = *w.game_state.simulation_time.read();
    let mut activity = HashMap::new();
    let live: HashMap<_, _> = w
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter(|t| block_stats(t.block).update)
        .map(|t| {
            if let Some(inactive) = idle(&t) {
                // A pulse changes the speed of a sleeping belt but only
                // an actual delivery or noSleep callback returns it to play.
                let waiting = inactive || is_plain_conveyor(t.block) && empty_belt(&t);
                activity.insert(*t.key(), waiting);
            }
            (*t.key(), (t.generation, t.block))
        })
        .collect();
    group.lock().prepare(&live, &activity);
    let mut changed = false;
    // A world processor can repeatedly replace earlier members and
    // revisit itself. Bound the extra work to a full map of new slots.
    let limit = live
        .len()
        .saturating_add((w.width as usize).saturating_mul(w.height as usize));
    for _ in 0..limit {
        let next = group.lock().next_update();
        let Some((index, pos, age)) = next else { break };
        let original = live.get(&pos).filter(|(generation, _)| *generation == age);
        let block = match original {
            Some(&(_, block)) => block,
            None => {
                // An earlier callback placed this building inside the pass.
                let Some(block) = w
                    .tiles
                    .get(&pos)
                    .filter(|t| t.generation == age && !t.modifiers.editor_placed)
                    .map(|t| t.block)
                else {
                    continue;
                };
                block
            }
        };
        let run = include(pos, age, block);
        if matches!(pass, Pass::Isolated)
            && !run
            && original.is_some()
            && !activity.contains_key(&pos)
        {
            continue;
        }
        let Some(mut t) = w
            .tiles
            .get_mut(&pos)
            .filter(|t| t.generation == age && t.block == block)
        else {
            continue;
        };
        // Building.update ages the modifier before consumption. Absent
        // buildings (including sleeping conveyors) keep the full duration.
        if let Pass::Live(power) = pass {
            if t.modifiers.time_scale != 1. || t.modifiers.remaining_ticks > 0. {
                t.modifiers.update(delta);
                changed = true;
            }
            use crate::game::building::{base_demand, BaseDemand};
            if let Some(demand) = base_demand(block) {
                let value = match demand {
                    _ if !t.enabled => 0.,
                    BaseDemand::Enabled => 1.,
                    BaseDemand::Power => power.get(&pos).copied().unwrap_or(0.).clamp(0., 1.),
                };
                if t.modifiers.base_efficiency != Some(value) {
                    t.modifiers.base_efficiency = Some(value);
                    changed = true;
                }
            }
        }
        // Sleep only if the belt was empty on entry. Sending its last
        // item still counts as activity for that entire tick.
        let inactive =
            idle(&t).map(|empty| empty || is_conduit(block) && !liquids::flow_due(&t, now));
        let tile = run.then(|| t.clone());
        drop(t);
        if !group.lock().observe(index, pos, age, inactive, delta) {
            continue;
        }
        if let Some(tile) = tile {
            changed |= update(tile);
        }
    }
    changed
}

/// Blocks with an updateTile driver in the shared pass.
fn has_turn(block: i16) -> bool {
    use crate::game::{building::FORCE, turrets::combat_turret};
    combat_turret(block)
        || block == FORCE.block
        || crate::game::building::projector(block).is_some()
        || matches!(
            block,
            244 | 251..=256 | 271 | 281 | 282 | 384 | 385 | 397 | super::dummy::BLOCK
        )
        || crate::network::economy::is_unit_payload_block(block)
        || matches!(block, 393..=409 | 416 | 417 | 426..=428)
        || heat::handles(block)
        || generators::building_turn(block)
        || liquids::handles(block)
        || crate::network::economy::active::Update::for_block(block).is_some()
}

/// Processors, producers, transport and defenses share one order. An empty
/// belt can vacate a slot, moving the last active building ahead of a gun.
pub(crate) fn simulate_active_buildings(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta: f32,
    power: &std::collections::HashMap<i32, f32>,
) -> bool {
    use crate::network::{combat::defense_driver, economy::active::Update};
    let programs = crate::network::simulation::logic::building_turns(world);
    let mut defend = defense_driver(world, out, delta);
    let mut thermal = heat::Turns::default();
    let mut regen = crate::network::economy::regen::Turns::default();
    let drivers = super::driver::Turns::begin(world, delta);
    let mut pads = super::landing::Turns::default();
    let mut passengers = false;
    let changed = walk(
        world,
        delta,
        Pass::Live(power),
        |pos, age, block| {
            programs.contains_key(&(pos, age))
                || has_turn(block)
                || crate::game::content::block_stats(block).unbuffered_consumer
        },
        |mut tile| {
            if let Some(turn) = programs.get(&(tile.position, tile.generation)) {
                return turn.run(world, out, delta);
            }
            let energy = power.get(&tile.position).copied();
            let changed = sample_consumption(world, &mut tile, delta);
            // Some groups (e.g. assembler stations) already advanced the
            // block and recorded its input check in their own cycle.
            let updated = if !has_turn(tile.block) {
                false
            } else if let Some(spec) = crate::game::building::projector(tile.block) {
                crate::network::economy::projectors::advance(
                    world,
                    tile.position,
                    spec,
                    delta,
                    energy.unwrap_or(0.),
                );
                true
            } else if crate::network::economy::is_unit_payload_block(tile.block) {
                crate::network::economy::unit_production_turn(
                    world,
                    out,
                    tile,
                    delta,
                    energy.unwrap_or(0.),
                )
            } else if matches!(tile.block, 393..=395) {
                let energy = energy.unwrap_or(0.);
                crate::network::economy::assembly::update(world, out, &tile, delta, energy)
            } else if tile.block == 396 {
                crate::network::economy::update_assembler_module(
                    world,
                    tile,
                    delta,
                    energy.unwrap_or(0.),
                )
            } else if matches!(tile.block, 398..=401) {
                passengers = true;
                super::payload_conveyor::update(world, out, tile.identity(), delta)
            } else if matches!(tile.block, 402 | 403) {
                super::payload_driver::update(world, out, tile, delta, energy.unwrap_or(0.))
            } else if matches!(tile.block, 408 | 409) {
                super::payload_loader::update(world, out, tile, delta, energy.unwrap_or(0.))
            } else if matches!(tile.block, 404 | 405) {
                super::payload_production::recycle(world, out, tile, delta, power)
            } else if matches!(tile.block, 406 | 407) {
                super::payload_production::build(world, out, tile, delta, power)
            } else if matches!(tile.block, 416 | 417) {
                super::payload_source::update(world, out, tile, delta)
            } else if tile.block == 281 {
                crate::network::economy::loader::update(
                    world,
                    out,
                    tile,
                    delta,
                    energy.unwrap_or(0.),
                )
            } else if tile.block == 282 {
                crate::network::economy::loader::unload(world, tile, delta)
            } else if tile.block == 252 {
                super::build_tower::tick(world, out, &tile, delta, energy.unwrap_or(0.))
            } else if tile.block == super::dummy::BLOCK {
                super::dummy::update(world, out, &tile, delta)
            } else if tile.block == 271 {
                super::driver::update(world, tile, delta, energy.unwrap_or(0.))
            } else if matches!(tile.block, 384 | 385 | 397) {
                crate::network::economy::stations::update(world, tile, delta, energy.unwrap_or(0.))
            } else if tile.block == crate::game::building::SHOCKWAVE.block {
                crate::network::combat::shockwave::update(
                    world,
                    out,
                    tile,
                    delta,
                    energy.unwrap_or(0.),
                )
            } else if matches!(tile.block, 244 | 251) {
                crate::network::economy::support::update_sensor(
                    world,
                    tile.position,
                    tile.generation,
                    delta,
                    energy.unwrap_or(0.),
                )
            } else if tile.block == crate::network::economy::REGEN_PROJECTOR_BLOCK {
                regen.update(world, tile, delta, energy.unwrap_or(0.));
                true
            } else if matches!(tile.block, 426..=428) {
                pads.update(world, out, &tile, delta, energy.unwrap_or(0.))
            } else if heat::handles(tile.block) {
                thermal.update(world, out, tile, delta, energy.unwrap_or(0.))
            } else if generators::building_turn(tile.block) {
                generators::update(world, out, tile, delta, energy.unwrap_or(0.))
            } else if liquids::handles(tile.block) {
                liquids::advance(world, out, tile, delta, energy)
            } else if let Some(update) = Update::for_block(tile.block) {
                update.advance(world, tile, delta, energy)
            } else {
                defend(tile, energy.unwrap_or(0.))
            };
            changed || updated
        },
    );
    regen.finish(world);
    pads.finish(world);
    changed
        | drivers.finish(world, delta)
        | (passengers && super::payload_conveyor::move_passengers(world))
}
