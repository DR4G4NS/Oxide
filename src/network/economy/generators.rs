//! Fuel, insolation and thermal generators. Consumers sample before the burn
//! counter advances. In particular the graph still gets the final fractional
//! tick, even when the last item has already left the inventory.
use super::{attributes, crafting, inventory_remove, stored_liquid_amount, support::lerp_delta};
use crate::network::{
    combat::enemy::damage_building,
    outbound::FrameEmit,
    wire::encode::{encode_build_destroyed_frame, encode_build_health_update_frame},
};
use crate::{
    game::{
        content::block_stats,
        environment::environment,
        production::{fuel, recipe, Fuel},
    },
    network::{
        buildings::{base::set_liquid, data::BuildingData, router::neighbors},
        world::{DynamicTile, DynamicWorld},
    },
};
use serde::{Deserialize, Serialize};

pub(crate) fn handles(id: i16) -> bool {
    matches!(id,308..=314|320..=322)
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Run {
    pub production: f32,
    pub time: f32,
    pub efficiency: f32,
    pub warmup: f32,
    multiplier: f32,
    duration: f32,
}
impl Default for Run {
    fn default() -> Self {
        Self {
            production: 0.,
            time: 0.,
            efficiency: 0.,
            warmup: 0.,
            multiplier: 1.,
            duration: 1.,
        }
    }
}
impl Run {
    pub(crate) fn valid(self, id: i16) -> bool {
        handles(id)
            && self.production.is_finite()
            && self.time.is_finite()
            && (0. ..=1.).contains(&self.efficiency)
            && self.warmup.is_finite()
            && (fuel(id, -1).is_none() || (0. ..=1.).contains(&self.warmup))
            && (0. ..=1.5).contains(&self.multiplier)
            && (1. ..=15.).contains(&self.duration)
    }
    pub(crate) fn get(t: &DynamicTile) -> Option<Self> {
        match t.building_data.as_deref() {
            Some(BuildingData::LiveGenerator(state)) => Some(*state),
            _ => None,
        }
    }
    fn load(t: &DynamicTile) -> Self {
        if let Some(run) = Self::get(t) {
            return run;
        }
        if let Some(BuildingData::Generation { efficiency, time }) = t.building_data.as_deref() {
            // The native tail omits warmup and both item multipliers.
            return Self {
                production: *efficiency,
                time: *time,
                ..Self::default()
            };
        }
        let mut run = Self::default();
        if t.production_progress > 0. && t.stored_item >= 0 {
            if let Some(kind) = fuel(t.block, t.stored_item) {
                run.multiplier = kind.efficiency;
                run.duration = kind.duration;
                run.time =
                    t.production_progress / (block_stats(t.block).fuel_duration * kind.duration);
            }
        }
        run
    }
}

fn selected(t: &DynamicTile) -> Option<(i16, Fuel)> {
    t.inventory
        .iter()
        .filter(|&&(id, n)| id >= 0 && n > 0)
        .filter_map(|&(id, _)| fuel(t.block, id).map(|f| (id, f)))
        .min_by_key(|p| p.0)
}

fn sample(
    w: &DynamicWorld,
    t: &DynamicTile,
    state: &mut Run,
    dt: f32,
    cheat: bool,
    item: Option<(i16, Fuel)>,
) {
    state.efficiency = f32::from(t.enabled);
    if !t.enabled && block_stats(t.block).no_update_disabled {
        return;
    }
    match t.block {
        309 | 320 => {
            let attr = environment(t.block).attribute;
            state.production = attributes::sum(w, t, attr) + attributes::ambient(w, attr);
        }
        313 | 314 => {
            let (factor, light) = {
                let rules = w.wave_rules.read();
                let darkness = if rules.lighting {
                    rules.ambient_light.map_or(0.99, |c| c[3])
                } else {
                    0.
                };
                (rules.solar_multiplier, 1. - darkness)
            };
            state.production = if t.enabled {
                factor * (attributes::ambient(w, 4) + light).max(0.)
            } else {
                0.
            };
        }
        _ => {
            if t.enabled || cheat {
                if let Some((_, f)) = item {
                    state.multiplier = f.efficiency;
                }
            }
            if !cheat {
                if block_stats(t.block).has_items && state.time <= 0. && item.is_none() {
                    state.efficiency = 0.;
                }
                for &(id, rate) in &recipe(t.block).unwrap().liquids {
                    state.efficiency = if dt <= 0.00000001 {
                        0.
                    } else {
                        state
                            .efficiency
                            .min(stored_liquid_amount(t, id) / (rate * dt))
                    };
                }
            }
            state.production = state.efficiency * state.multiplier;
        }
    }
}

/// Initial graph evaluation can precede the first building update.
pub(super) fn production(w: &DynamicWorld, t: &DynamicTile, dt: f32) -> f32 {
    if let Some((production, _)) = crate::network::buildings::base::generator_state(t) {
        return production;
    }
    let mut state = Run::load(t);
    let cheat = w.wave_rules.read().team_rule(t.team).cheat;
    sample(w, t, &mut state, dt, cheat, selected(t));
    state.production
}

/// Use a local Arc stream so unrelated entity iteration cannot move a
/// generator's blast check to another frame.
pub(crate) fn spark_seed(w: &DynamicWorld, pos: i32) -> i64 {
    (i64::from(pos) << 32) | i64::from(w.game_state.simulation_time.read().to_bits())
}

fn explosive_input(w: &DynamicWorld, t: &DynamicTile, dt: f32) -> bool {
    if !matches!(t.block, 308 | 310) || !w.wave_rules.read().reactor_explosions {
        return false;
    }
    let Some(id) = t
        .inventory
        .iter()
        .filter_map(|&(id, n)| (n > 0 && super::item_explosiveness(id) >= 0.5).then_some(id))
        .min()
    else {
        return false;
    };
    let chance = dt * 0.06 * (super::item_explosiveness(id) - 0.5).clamp(0., 1.);
    crate::engine::arc_rand::ArcRand::new(spark_seed(w, t.position)).next_float() < chance
}

fn advance(w: &DynamicWorld, out: &dyn FrameEmit, mut t: DynamicTile, delta: f32) -> bool {
    let stats = block_stats(t.block);
    let cheat = w.wave_rules.read().team_rule(t.team).cheat;
    let dt = delta * t.modifiers.time_scale;
    let item = selected(&t);
    let before = Run::load(&t);
    let mut state = before;
    sample(w, &t, &mut state, dt, cheat, item);
    let mut changed = false;
    if state.efficiency > 0. && !cheat && explosive_input(w, &t, dt) {
        if let Some((gone, hp)) = damage_building(w, t.position, 4.) {
            let frame = if gone {
                encode_build_destroyed_frame(t.position)
            } else {
                encode_build_health_update_frame(&[(t.position, hp)])
            };
            if let Ok(frame) = frame {
                out.broadcast(frame);
            }
            if gone {
                return true;
            }
            changed = true;
        }
    }
    if let Some(defaults) = fuel(t.block, -1) {
        let valid = state.efficiency > 0.;
        state.warmup = lerp_delta(state.warmup, f32::from(valid), defaults.warmup, delta);
        if valid {
            if !cheat {
                for &(id, rate) in &recipe(t.block).unwrap().liquids {
                    let left = stored_liquid_amount(&t, id) - rate * (dt * state.efficiency);
                    set_liquid(&mut t, id, left.max(0.));
                    changed = true;
                }
            }
            if let Some((_, f)) = item {
                state.duration = f.duration;
            }
            if stats.has_items && state.time <= 0. {
                if let Some((id, _)) = item {
                    inventory_remove(&mut t.inventory, id, 1);
                    t.stored_item = id;
                }
                state.time = 1.;
                changed = true;
            }
        }
        state.time -= dt / (stats.fuel_duration * state.duration);
    } else {
        state.warmup = if t.enabled { state.production } else { 0. };
    }
    if t.enabled || !stats.no_update_disabled {
        if let Some(r) = recipe(t.block) {
            for &(id, rate, _) in &r.fluids {
                let amount = stored_liquid_amount(&t, id);
                let extra = (state.production * dt * rate).min(stats.liquid_capacity - amount);
                set_liquid(&mut t, id, (amount + extra).max(0.));
                changed |= extra != 0.;
                if amount + extra > 0.0001 {
                    let adj = neighbors(w, &t);
                    changed |=
                        crafting::dump_liquid(w, &mut t, &crafting::Craft::default(), &adj, id);
                }
            }
        }
    }
    let Some(mut live) = w
        .tiles
        .get_mut(&t.position)
        .filter(|q| q.identity() == t.identity())
    else {
        return false;
    };
    live.inventory = t.inventory;
    live.liquid_inventory = t.liquid_inventory;
    live.stored_liquid = t.stored_liquid;
    live.liquid_amount = t.liquid_amount;
    live.stored_item = t.stored_item;
    live.production_progress = state.time.max(0.) * (stats.fuel_duration * state.duration);
    live.building_data = Some(Box::new(BuildingData::LiveGenerator(state)));
    changed || state != before
}

pub(crate) fn run(w: &DynamicWorld, out: &dyn FrameEmit, delta: f32) -> bool {
    let mut keys: Vec<_> = w
        .tiles
        .iter()
        .filter(|t| handles(t.block))
        .map(|t| (t.generation, t.position))
        .collect();
    keys.sort_unstable();
    let mut changed = false;
    for (generation, pos) in keys {
        let Some(t) = w
            .tiles
            .get(&pos)
            .filter(|t| t.generation == generation && handles(t.block))
            .map(|t| t.clone())
        else {
            continue;
        };
        changed |= advance(w, out, t, delta);
    }
    changed
}
