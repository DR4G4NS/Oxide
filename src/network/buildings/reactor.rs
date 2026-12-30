//! Thorium and impact reactors.
//!
//! Temperature, externally delivered heat and generator efficiency are
//! distinct. Fuel clocks use unscaled game time and can fire once per update.
//! Native saves retain the power sample and temperature or warmup only.

use crate::game::{content::block_stats, production::recipe, reactor::reactor};
use crate::network::{
    buildings::{base::set_liquid, data::BuildingData},
    economy::{
        compute_power_efficiency, continuous_liquid_efficiency, generators::Run, heat::approach,
        inventory_add, inventory_count, inventory_remove, lerp_delta, stored_liquid_amount,
    },
    world::{DynamicTile, DynamicWorld},
};
pub const THORIUM_REACTOR_BLOCK: i16 = 315;
pub const THORIUM_ITEM: i16 = 7;
pub const CRYOFLUID: i16 = 3;
pub const ITEM_CAPACITY: i32 = 30;
pub const ITEM_DURATION: f32 = 360.0;
pub const HEATING: f32 = 0.005;
pub const COOLANT_POWER: f32 = 0.125;
pub const HEAT_CONSUME_RATE: f32 = 10.0;
pub const AMBIENT_COOLDOWN_TIME: f32 = 60.0 * 20.0;
pub const OVERHEAT_THRESHOLD: f32 = 0.999;
pub const EXPLOSION_RADIUS: f32 = 19.0 * 8.0;
pub const EXPLOSION_DAMAGE: f32 = 1250.0 * 4.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NuclearReactorState {
    pub fuel: i32,
    pub coolant: f32,
    pub heat: f32,
    pub fuel_timer: f32,
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NuclearReactorStep {
    pub state: NuclearReactorState,
    pub fuel_consumed: i32,
    pub coolant_consumed: f32,
    pub overheated: bool,
}

/// Pure official-state transition, separated from storage/network concerns.
pub fn advance_nuclear_reactor(
    mut state: NuclearReactorState,
    delta_ticks: f32,
    time_scale: f32,
) -> NuclearReactorStep {
    let dt = delta_ticks.max(0.);
    state.fuel_timer += dt;
    update_core(state, dt, time_scale.max(0.)).0
}

fn update_core(
    mut state: NuclearReactorState,
    delta: f32,
    scale: f32,
) -> (NuclearReactorStep, f32) {
    let spec = reactor(THORIUM_REACTOR_BLOCK).unwrap();
    let mut fuel_consumed = 0;
    state.fuel = state.fuel.max(0);
    if state.enabled && state.fuel > 0 {
        let load = state.fuel as f32 / block_stats(THORIUM_REACTOR_BLOCK).item_capacity as f32;
        let increment = load * spec.heating * (delta * scale).min(4.);
        state.heat += increment;
        let penalty = if state.heat > increment {
            state.heat * spec.heat_cost
        } else {
            0.
        };
        if state.fuel_timer >= spec.duration / (scale + penalty) {
            state.fuel -= 1;
            fuel_consumed = 1;
            state.fuel_timer = 0.;
        }
    } else {
        state.heat = (state.heat - delta / spec.ambient_time).max(0.);
    }

    let coolant_consumed = state
        .coolant
        .max(0.0)
        .min(state.heat.max(0.0) / spec.cooling);
    state.coolant = (state.coolant - coolant_consumed).max(0.0);
    let temperature = state.heat - coolant_consumed * spec.cooling;
    state.heat = temperature.clamp(0.0, 1.0);
    let overheated = state.heat >= OVERHEAT_THRESHOLD;

    (
        NuclearReactorStep {
            state,
            fuel_consumed,
            coolant_consumed,
            overheated,
        },
        temperature,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReactorOverheat {
    pub position: i32,
    pub explosion_enabled: bool,
}

/// A restored building gets a fresh Interval. In a running game the first
/// trigger is measured from the origin of the level clock. The pure stepping
/// entry points also support an unstarted world with a zero clock.
fn elapsed(now: f32, last: f32, previous: f32, delta: f32) -> f32 {
    if now == 0. {
        previous + delta
    } else if now < last {
        f32::MAX
    } else {
        now - last
    }
}

pub(crate) fn advance(
    world: &DynamicWorld,
    mut tile: DynamicTile,
    delta: f32,
    status: f32,
) -> (bool, bool) {
    let (changed, overheated) = advance_module(world, &mut tile, delta, status);
    let Some(mut live) = world
        .tiles
        .get_mut(&tile.position)
        .filter(|q| q.identity() == tile.identity())
    else {
        return (false, false);
    };
    live.inventory = tile.inventory;
    live.liquid_inventory = tile.liquid_inventory;
    live.stored_item = -1;
    live.stored_liquid = tile.stored_liquid;
    live.liquid_amount = tile.liquid_amount;
    live.production_progress = tile.production_progress;
    live.output_liquid_amount = tile.output_liquid_amount;
    live.power_stored = tile.power_stored;
    live.building_data = tile.building_data;
    (changed, overheated)
}

/// A carried reactor has its own fuel clock, heat and coolant. Its packed
/// position can already belong to another building in the world.
pub(crate) fn advance_module(
    world: &DynamicWorld,
    tile: &mut DynamicTile,
    delta: f32,
    status: f32,
) -> (bool, bool) {
    let previous_power = tile.power_stored;
    let previous_liquid = tile.liquid_amount;
    let block = tile.block;
    let spec = reactor(block).unwrap();
    let recipe = recipe(block).unwrap();
    let item = recipe.items[0].0;
    let (fluid, rate) = recipe.liquids[0];
    let scale = tile.modifiers.time_scale;
    let dt = delta * scale;
    let now = *world.game_state.simulation_time.read();
    let cheat = world.wave_rules.read().team_rule(tile.team).cheat;
    let mut run = Run::load(tile);
    let before = run;
    if Run::get(tile).is_none() && tile.production_progress > 0. {
        // Older Oxide saves kept one reserved blast compound outside
        // ItemModule and stored remaining time. Return it exactly once.
        if block == 316 && tile.stored_item == item {
            inventory_add(&mut tile.inventory, item, 1);
            tile.production_progress =
                (spec.duration - tile.production_progress).clamp(0., spec.duration);
        }
        run.last_consumption = now - delta - tile.production_progress.min(spec.duration);
    }
    let mut timer = elapsed(now, run.last_consumption, tile.production_progress, delta);
    let fuel = inventory_count(&tile.inventory, item);
    let coolant = stored_liquid_amount(tile, fluid);
    let mut consumed = false;
    let mut overheated = false;
    run.efficiency = if !tile.enabled {
        0.
    } else if cheat {
        1.
    } else if fuel < 1 || dt <= 0.00000001 {
        0.
    } else {
        continuous_liquid_efficiency(tile, fluid, rate, dt)
    };
    if block == THORIUM_REACTOR_BLOCK {
        let (result, temperature) = update_core(
            NuclearReactorState {
                fuel,
                coolant,
                heat: run.heat,
                fuel_timer: timer,
                enabled: tile.enabled,
            },
            delta,
            scale,
        );
        // Smoke is sampled after cooling but before clamping the heat
        // and testing for a meltdown. The blast shares its random stream.
        if temperature > 0.3 {
            let smoke = 1. + (temperature - 0.3) / 0.7;
            let mut events = world.game_state.extras.destruction.lock();
            if events.rand.chance(f64::from(smoke) / 20. * f64::from(dt)) {
                events.rand.effect_position();
            }
        }
        timer = result.state.fuel_timer;
        consumed = result.fuel_consumed > 0;
        overheated = result.overheated;
        run.production = if tile.enabled {
            fuel as f32 / block_stats(block).item_capacity as f32
        } else {
            0.
        };
        run.warmup = run.production;
        run.heat = result.state.heat;
        run.heat_output = approach(
            run.heat_output,
            if run.production > 0. {
                run.heat * spec.heat_output
            } else {
                0.
            },
            spec.heat_speed * dt * delta,
        );
        if result.coolant_consumed > 0. {
            set_liquid(tile, fluid, result.state.coolant);
        }
    } else {
        tile.power_stored = status;
        if !cheat {
            run.efficiency = run.efficiency.min(status);
            if run.efficiency > 0. {
                set_liquid(
                    tile,
                    fluid,
                    (coolant - rate * (dt * run.efficiency)).max(0.),
                );
            }
        }
        if run.efficiency >= 0.9999 && status >= 0.99 {
            run.warmup = lerp_delta(run.warmup, 1., spec.warmup * scale, delta);
            if (run.warmup - 1.).abs() <= 0.001 {
                run.warmup = 1.;
            }
            if timer >= spec.duration / scale {
                timer = 0.;
                consumed = true;
            }
        } else {
            run.warmup = lerp_delta(run.warmup, 0., 0.01, delta);
        }
        run.heat = run.warmup;
        run.production = f64::from(run.warmup).powf(5.) as f32;
    }
    if consumed {
        run.last_consumption = now;
        inventory_remove(&mut tile.inventory, item, 1);
    }
    let changed = run != before
        || consumed
        || tile.liquid_amount != previous_liquid
        || tile.power_stored != previous_power;
    tile.stored_item = -1;
    tile.production_progress = timer;
    tile.output_liquid_amount = run.heat;
    tile.building_data = Some(Box::new(BuildingData::LiveGenerator(run)));
    (changed, overheated)
}

fn ordered(world: &DynamicWorld, id: i16) -> Vec<DynamicTile> {
    let mut nodes: Vec<_> = world
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter(|t| t.block == id)
        .map(|t| t.clone())
        .collect();
    nodes.sort_unstable_by_key(|t| (t.generation, t.position));
    nodes
}
pub(crate) fn impact(world: &DynamicWorld, delta: f32) -> bool {
    let tiles = ordered(world, 316);
    if tiles.is_empty() {
        return false;
    }
    let graph = compute_power_efficiency(world);
    let mut changed = false;
    for tile in tiles {
        let status = graph.get(&tile.position).copied().unwrap_or(0.);
        changed |= advance(world, tile, delta, status).0;
    }
    changed
}

pub fn tick(world: &DynamicWorld, delta: f32) -> (bool, Vec<ReactorOverheat>) {
    let mut changed = false;
    let mut events = vec![];
    for tile in ordered(world, THORIUM_REACTOR_BLOCK) {
        let position = tile.position;
        let (dirty, overheated) = advance(world, tile, delta, 0.);
        changed |= dirty;
        if overheated {
            events.push(ReactorOverheat {
                position,
                explosion_enabled: world.wave_rules.read().reactor_explosions,
            });
        }
    }
    (changed, events)
}

pub fn fuel_fullness(world: &DynamicWorld, position: i32) -> f32 {
    world.tiles.get(&position).map_or(0.0, |tile| {
        tile.inventory
            .iter()
            .find_map(|(item, amount)| (*item == THORIUM_ITEM).then_some(*amount))
            .unwrap_or(0)
            .max(0) as f32
            / ITEM_CAPACITY as f32
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_uncoolled_reactor_overheats_at_official_rate() {
        let state = NuclearReactorState {
            fuel: 30,
            coolant: 0.0,
            heat: 0.0,
            fuel_timer: 0.0,
            enabled: true,
        };
        let first = advance_nuclear_reactor(state, 1.0, 1.0);
        assert!(
            (first.state.heat - HEATING).abs() < 1e-5,
            "full uncooled reactor heats at {HEATING}/tick, got {}",
            first.state.heat
        );
        assert!(!first.overheated);
        // Fuel burn (heatConsumeRate) lowers fullness, so time-to-meltdown is
        // longer than the naive 1/heating = 200 ticks of a frozen-full core.
        let mut step = first;
        let mut overheat_tick = 0;
        for tick in 2..=2_000 {
            step = advance_nuclear_reactor(step.state, 1.0, 1.0);
            if step.overheated {
                overheat_tick = tick;
                break;
            }
        }
        assert!(
            overheat_tick >= 200,
            "naive full-core bound is 200 ticks; fuel drain only delays (tick {overheat_tick})"
        );
        assert!(
            overheat_tick > 0,
            "full uncooled reactor must eventually overheat"
        );
        assert!(step.state.heat >= OVERHEAT_THRESHOLD);
    }

    #[test]
    fn heat_integration_caps_the_batch_delta_at_four_ticks() {
        // B11: NuclearReactor$NuclearReactorBuild.updateTile JAR offsets
        // 43-68 apply `Math.min(delta(), 4f)` per frame; a single laggy
        // step (delta 10 or 60) contributes at most 4 * heating.
        let state = NuclearReactorState {
            fuel: 30,
            coolant: 0.0,
            heat: 0.0,
            fuel_timer: 0.0,
            enabled: true,
        };
        let capped = advance_nuclear_reactor(state, 10.0, 1.0);
        assert!((capped.state.heat - 0.005 * 4.0).abs() < 0.0001);
        let capped_60 = advance_nuclear_reactor(state, 60.0, 1.0);
        assert!((capped_60.state.heat - 0.005 * 4.0).abs() < 0.0001);
        // At 60 TPS (delta = 1) the cap never binds and the integration is
        // exactly fullness * heating per tick.
        let per_tick = advance_nuclear_reactor(state, 1.0, 1.0);
        assert!((per_tick.state.heat - 0.005).abs() < 0.0001);
        // timeScale is part of delta(): scaled 2 ticks still cap at 4.
        let scaled = advance_nuclear_reactor(state, 3.0, 2.0);
        assert!((scaled.state.heat - 0.005 * 4.0).abs() < 0.0001);
    }

    #[test]
    fn cryofluid_removes_heat_by_coolant_power() {
        let result = advance_nuclear_reactor(
            NuclearReactorState {
                fuel: 30,
                coolant: 1.0,
                heat: 0.6,
                fuel_timer: 0.0,
                enabled: false,
            },
            0.0,
            1.0,
        );
        assert!((result.state.heat - (0.6 - 0.125)).abs() < 0.0001);
        assert_eq!(result.coolant_consumed, 1.0);
    }
}
