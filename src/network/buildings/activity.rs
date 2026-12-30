//! Empty conveyors and conduits leave Groups.build after a second. The
//! building remains present in the tile map and can still accept input.
use crate::network::{
    economy::{generators, heat, is_conduit, is_plain_conveyor, liquids, sample_consumption},
    world::{DynamicTile, DynamicWorld},
};

#[cfg(test)]
mod audit;
pub(crate) mod checkpoint;

fn updating(t: &DynamicTile) -> bool {
    !t.modifiers.editor_placed && crate::game::content::block_stats(t.block).update
}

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
    mut update: impl FnMut(DynamicTile) -> bool,
) -> bool {
    walk(
        w,
        delta,
        Pass::Isolated,
        |_, _, block| include(block).then_some(()),
        |(), tile| update(tile),
    )
}

enum Pass<'a> {
    Isolated,
    Live(&'a std::collections::HashMap<i32, f32>),
}

fn walk<T>(
    w: &DynamicWorld,
    delta: f32,
    pass: Pass<'_>,
    select: impl Fn(i32, u64, i16) -> Option<T>,
    mut update: impl FnMut(T, DynamicTile) -> bool,
) -> bool {
    use std::collections::HashMap;
    let group = &w.game_state.extras.buildings;
    let now = *w.game_state.simulation_time.read();
    let mut activity = HashMap::new();
    let live: HashMap<_, _> = w
        .tiles
        .iter()
        .filter(|t| updating(t))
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
        let turn = select(pos, age, block);
        if matches!(pass, Pass::Isolated)
            && turn.is_none()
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
        let empty_site = matches!(pass, Pass::Live(_))
            && super::construction::is_construct_block(block)
            && t.stored_amount == 0;
        let tile = turn.map(|turn| (turn, t.clone()));
        drop(t);
        if !group.lock().observe(index, pos, age, inactive, delta) {
            continue;
        }
        if empty_site {
            group.lock().suspend(pos, age);
        }
        if let Some((turn, tile)) = tile {
            changed |= update(turn, tile);
        }
    }
    changed
}

/// Select once per slot. The same result decides whether to clone the
/// tile and which driver gets it. Some unbuffered consumers only need to
/// publish their demand for the next power graph update.
enum Turn<'a> {
    Logic(&'a crate::network::simulation::logic::BuildingTurn),
    Projector(&'static crate::game::building::ProjectorStats),
    Sensor,
    AutoDoor,
    Diode,
    Display,
    Beam,
    BuildTower,
    Regen,
    Shockwave,
    MassDriver,
    CargoLoader,
    CargoPad,
    Repair,
    UnitProduction,
    Assembler,
    AssemblerModule,
    PayloadConveyor,
    PayloadDriver,
    Recycler,
    PayloadFactory,
    Container,
    PayloadSource,
    Dummy,
    Landing,
    Accelerator,
    Heat,
    Generator,
    Liquid,
    Economy(crate::network::economy::active::Update),
    Defense,
    Consumption,
}

impl Turn<'_> {
    fn for_block(block: i16) -> Option<Self> {
        use crate::{
            game::{building::projector, content::block_stats, turrets::combat_turret},
            network::economy::{self, active::Update},
        };
        if let Some(spec) = projector(block) {
            return Some(Self::Projector(spec));
        }
        Some(match block {
            244 | 251 => Self::Sensor,
            239 => Self::AutoDoor,
            439 => Self::Display,
            305 => Self::Diode,
            317 | 318 => Self::Beam,
            252 => Self::BuildTower,
            economy::REGEN_PROJECTOR_BLOCK => Self::Regen,
            economy::SHOCKWAVE_TOWER_BLOCK => Self::Shockwave,
            271 => Self::MassDriver,
            281 => Self::CargoLoader,
            282 => Self::CargoPad,
            384 | 385 | 397 => Self::Repair,
            b if economy::is_unit_payload_block(b) => Self::UnitProduction,
            393..=395 => Self::Assembler,
            396 => Self::AssemblerModule,
            398..=401 => Self::PayloadConveyor,
            402 | 403 => Self::PayloadDriver,
            404 | 405 => Self::Recycler,
            406 | 407 => Self::PayloadFactory,
            408 | 409 => Self::Container,
            416 | 417 => Self::PayloadSource,
            super::dummy::BLOCK => Self::Dummy,
            426..=428 => Self::Landing,
            super::accelerator::BLOCK => Self::Accelerator,
            b if heat::handles(b) => Self::Heat,
            b if generators::building_turn(b) => Self::Generator,
            b if liquids::handles(b) => Self::Liquid,
            255 | 256 | economy::FORCE_PROJECTOR_BLOCK => Self::Defense,
            b if combat_turret(b) => Self::Defense,
            _ => {
                if let Some(step) = Update::for_block(block) {
                    return Some(Self::Economy(step));
                }
                if !block_stats(block).unbuffered_consumer {
                    return None;
                }
                Self::Consumption
            }
        })
    }
}

/// Processors, producers, transport and defenses share one order. An empty
/// belt can vacate a slot, moving the last active building ahead of a gun.
pub(crate) fn simulate_active_buildings(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta: f32,
    power: &std::collections::HashMap<i32, f32>,
) -> bool {
    use crate::network::{combat, economy, simulation::logic};
    let programs = logic::building_turns(world);
    let mut defend = combat::defense_driver(world, out, delta);
    let mut thermal = heat::Turns::default();
    let mut diodes = economy::Diodes::default();
    let mut regen = economy::regen::Turns::default();
    let drivers = super::driver::Turns::begin(world, delta);
    let mut pads = super::landing::Turns::default();
    let mut passengers = false;
    let changed = walk(
        world,
        delta,
        Pass::Live(power),
        |pos, age, block| {
            programs
                .get(&(pos, age))
                .map(Turn::Logic)
                .or_else(|| Turn::for_block(block))
        },
        |turn, mut tile| {
            let supply = power.get(&tile.position).copied();
            let energy = supply.unwrap_or(0.);
            let changed =
                !matches!(turn, Turn::Logic(_)) && sample_consumption(world, &mut tile, delta);
            let updated = match turn {
                Turn::Logic(program) => program.run(world, out, delta),
                Turn::Projector(spec) => {
                    economy::projectors::advance(world, tile.position, spec, delta, energy);
                    true
                }
                Turn::Sensor => economy::support::update_sensor(
                    world,
                    tile.position,
                    tile.generation,
                    delta,
                    energy,
                ),
                Turn::AutoDoor => economy::doors::update(world, out, &tile),
                Turn::Display => super::logic_io::update_display(world, &tile),
                Turn::Diode => diodes.update(world, &tile),
                Turn::Beam => {
                    let changed = economy::update_beam(world, &tile);
                    if changed {
                        diodes = economy::Diodes::default();
                    }
                    changed
                }
                Turn::BuildTower => super::build_tower::live_turn(world, out, &tile, delta, energy),
                Turn::Regen => {
                    regen.update(world, tile, delta, energy);
                    true
                }
                Turn::Shockwave => combat::shockwave::update(world, out, tile, delta, energy),
                Turn::MassDriver => super::driver::update(world, tile, delta, energy),
                Turn::CargoLoader => economy::loader::update(world, out, tile, delta, energy),
                Turn::CargoPad => economy::loader::unload(world, tile, delta),
                Turn::Repair => economy::stations::update(world, tile, delta, energy),
                Turn::UnitProduction => {
                    economy::unit_production_turn(world, out, tile, delta, energy)
                }
                Turn::Assembler => economy::assembly::update(world, out, &tile, delta, energy),
                Turn::AssemblerModule => {
                    economy::update_assembler_module(world, tile, delta, energy)
                }
                Turn::PayloadConveyor => {
                    passengers = true;
                    super::payload_conveyor::update(world, out, tile.identity(), delta)
                }
                Turn::PayloadDriver => {
                    super::payload_driver::update(world, out, tile, delta, energy)
                }
                Turn::Recycler => {
                    super::payload_production::recycle(world, out, tile, delta, power)
                }
                Turn::PayloadFactory => {
                    super::payload_production::build(world, out, tile, delta, power)
                }
                Turn::Container => super::payload_loader::update(world, out, tile, delta, energy),
                Turn::PayloadSource => super::payload_source::update(world, out, tile, delta),
                Turn::Dummy => super::dummy::update(world, out, &tile, delta),
                Turn::Landing => pads.update(world, out, &tile, delta, energy),
                Turn::Accelerator => super::accelerator::update(world, &tile, delta, energy),
                Turn::Heat => thermal.update(world, out, tile, delta, energy),
                Turn::Generator => generators::update(world, out, tile, delta, energy),
                Turn::Liquid => liquids::advance(world, out, tile, delta, supply),
                Turn::Economy(step) => step.advance(world, tile, delta, supply),
                Turn::Defense => defend(tile, energy, &mut thermal),
                Turn::Consumption => false,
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
