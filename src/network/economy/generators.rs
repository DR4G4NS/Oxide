//! Fuel, insolation and thermal generators. Consumers sample before the burn
//! counter advances. In particular the graph still gets the final fractional
//! tick, even when the last item has already left the inventory.
use super::{attributes, crafting, inventory_remove, stored_liquid_amount, support::lerp_delta};
use crate::game::reactor::reactor;
use crate::network::{
    combat::enemy::damage_building, outbound::FrameEmit, wire::encode::encode_build_destroyed_frame,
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
    matches!(id,308..=316|320..=324)
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Run {
    pub heat: f32,
    pub heat_output: f32,
    pub last_consumption: f32,
    pub instability: f32,
    pub optional: f32,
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
            heat: 0.,
            heat_output: 0.,
            last_consumption: 0.,
            instability: 0.,
            optional: 0.,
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
            && self.heat.is_finite()
            && self.heat >= 0.
            && self.heat_output.is_finite()
            && self.heat_output >= 0.
            && self.last_consumption.is_finite()
            && (self.last_consumption >= 0.
                || reactor(id).is_some_and(|s| self.last_consumption >= -s.duration - 1.))
            && (!matches!(id, 315 | 316) || self.heat <= 1.)
            && (0. ..=1.).contains(&self.instability)
            && (0. ..=1.).contains(&self.optional)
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
    pub(crate) fn load(t: &DynamicTile) -> Self {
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
        if matches!(t.block, 315 | 316) {
            run.heat = t.output_liquid_amount.clamp(0., 1.);
            if t.block == 316 {
                run.warmup = run.heat;
            }
            return run;
        }
        if matches!(t.block, 323 | 324) {
            run.heat = t.output_liquid_amount.max(0.);
            run.warmup = t.transport_progress.clamp(0., 1.);
        }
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
            if t.modifiers.carried.is_none() {
                state.production = attributes::sum(w, t, attr) + attributes::ambient(w, attr);
            }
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
    if t.block == 315 {
        return (super::inventory_count(
            &t.inventory,
            crate::network::buildings::reactor::THORIUM_ITEM,
        ) as f32
            / block_stats(315).item_capacity as f32)
            .clamp(0., 1.);
    }
    if t.block == 316 {
        return f64::from(t.output_liquid_amount.clamp(0., 1.)).powf(5.) as f32;
    }
    let mut state = Run::load(t);
    let cheat = w.wave_rules.read().team_rule(t.team).cheat;
    sample(w, t, &mut state, dt, cheat, selected(t));
    if t.block == 323 {
        let heat = state.heat.max(super::heat::erekir_heat_at(w, t.position));
        state.production *= (heat / reactor(323).unwrap().heat_required).clamp(0., 1.);
    }
    state.production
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
    w.game_state
        .extras
        .destruction
        .lock()
        .rand
        .chance(f64::from(chance))
}

pub(super) fn advance(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    mut t: DynamicTile,
    delta: f32,
    received: f32,
) -> bool {
    let Some((state, changed, critical)) = cycle(w, Some(out), &mut t, delta, received) else {
        return true;
    };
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
    store(&mut live, state);
    drop(live);
    if critical {
        if damage_building(w, t.position, f32::MAX).is_some_and(|q| q.0) {
            if let Ok(frame) = encode_build_destroyed_frame(t.position) {
                out.broadcast(frame);
            }
        }
        return true;
    }
    changed
}

pub(super) fn in_flight(w: &DynamicWorld, t: &mut DynamicTile, delta: f32) -> Option<(Run, bool)> {
    let (state, changed, critical) = cycle(w, None, t, delta, 0.)?;
    if critical {
        return None;
    }
    store(t, state);
    Some((state, changed))
}

fn store(t: &mut DynamicTile, state: Run) {
    let stats = block_stats(t.block);
    t.production_progress = state.time.max(0.) * (stats.fuel_duration * state.duration);
    if matches!(t.block, 323 | 324) {
        t.output_liquid_amount = state.heat;
        t.transport_progress = state.warmup;
    }
    t.building_data = Some(Box::new(BuildingData::LiveGenerator(state)));
}

fn cycle(
    w: &DynamicWorld,
    out: Option<&dyn FrameEmit>,
    t: &mut DynamicTile,
    delta: f32,
    received: f32,
) -> Option<(Run, bool, bool)> {
    let stats = block_stats(t.block);
    let cheat = w.wave_rules.read().team_rule(t.team).cheat;
    let dt = delta * t.modifiers.time_scale;
    let item = selected(t);
    let before = Run::load(t);
    let mut state = before;
    sample(w, t, &mut state, dt, cheat, item);
    let mut changed = false;
    if state.efficiency > 0. && !cheat && explosive_input(w, t, dt) {
        if let Some(out) = out {
            let hit = damage_building(w, t.position, 4.);
            w.game_state
                .extras
                .destruction
                .lock()
                .rand
                .effect_position();
            if let Some((gone, _)) = hit {
                if gone {
                    if let Ok(frame) = encode_build_destroyed_frame(t.position) {
                        out.broadcast(frame);
                    }
                    return None;
                }
                changed = true;
            }
        } else {
            w.game_state
                .extras
                .destruction
                .lock()
                .rand
                .effect_position();
            t.health = (t.health - 4.).max(0.);
            changed = true;
            if t.health <= 0. {
                return None;
            }
        }
    }
    if t.block == 323 {
        let spec = reactor(t.block).unwrap();
        // The variable reactor samples coolant before applying the heat
        // scale. This also leaves the optional efficiency unscaled.
        state.optional = state.efficiency;
        if t.enabled || cheat {
            let target = (state.heat / spec.heat_required).clamp(0., 1.);
            let met = if target <= 0.000001 {
                1.
            } else {
                (state.efficiency / target).clamp(0., 1.)
            };
            state.instability = if met >= 0.99999 {
                super::heat::approach(state.instability, 0., 0.5 * delta)
            } else {
                super::heat::approach(state.instability, 1., spec.instability * (1. - met) * delta)
            };
            state.efficiency *= target;
        }
        if !cheat && state.efficiency > 0. {
            let (id, rate) = recipe(t.block).unwrap().liquids[0];
            let left = stored_liquid_amount(t, id) - rate * (dt * state.efficiency);
            set_liquid(t, id, left.max(0.));
            changed = true;
        }
        state.production = state.efficiency;
        state.warmup = lerp_delta(
            state.warmup,
            f32::from(state.production > 0.),
            spec.warmup,
            delta,
        );
        // Flux vapor checks its chance at the center of the reactor.
        w.game_state.extras.destruction.lock().rand.next_float();
        state.heat = received;
    } else if let Some(defaults) = fuel(t.block, -1) {
        let valid = state.efficiency > 0.;
        state.warmup = lerp_delta(state.warmup, f32::from(valid), defaults.warmup, delta);
        if valid {
            w.game_state
                .extras
                .destruction
                .lock()
                .rand
                .effect_delta(f64::from(0.01f32), delta);
            if !cheat {
                for &(id, rate) in &recipe(t.block).unwrap().liquids {
                    let left = stored_liquid_amount(t, id) - rate * (dt * state.efficiency);
                    set_liquid(t, id, left.max(0.));
                    changed = true;
                }
            }
            if let Some((_, f)) = item {
                state.duration = f.duration;
            }
            if stats.has_items && state.time <= 0. {
                w.game_state
                    .extras
                    .destruction
                    .lock()
                    .rand
                    .effect_position();
                if let Some((id, _)) = item {
                    inventory_remove(&mut t.inventory, id, 1);
                    t.stored_item = id;
                }
                state.time = 1.;
                changed = true;
            }
        }
        state.time -= dt / (stats.fuel_duration * state.duration);
        if let Some(spec) = reactor(t.block) {
            state.heat = super::heat::approach(
                state.heat,
                spec.heat_output * state.efficiency,
                spec.heat_speed * dt * delta,
            );
        }
    } else {
        if t.enabled && state.production > 0.1 && matches!(t.block, 309 | 320) {
            let chance = if t.block == 309 { 0.011f32 } else { 0.04f32 };
            w.game_state
                .extras
                .destruction
                .lock()
                .rand
                .effect_delta(f64::from(chance), delta);
        }
        state.warmup = if t.enabled { state.production } else { 0. };
    }
    if t.enabled || !stats.no_update_disabled {
        if let Some(r) = recipe(t.block) {
            for &(id, rate, _) in &r.fluids {
                let amount = stored_liquid_amount(t, id);
                let extra = (state.production * dt * rate).min(stats.liquid_capacity - amount);
                set_liquid(t, id, (amount + extra).max(0.));
                changed |= extra != 0.;
                if out.is_some() && amount + extra > 0.0001 {
                    let adj = neighbors(w, t);
                    changed |= crafting::dump_liquid(w, t, 0, &adj, id);
                }
            }
        }
    }
    let full = fuel(t.block, -1).is_some_and(|f| f.explode_on_full)
        && recipe(t.block)
            .unwrap()
            .fluids
            .iter()
            .any(|&(id, _, _)| stored_liquid_amount(t, id) >= stats.liquid_capacity - 0.01);
    Some((
        state,
        changed || state != before,
        state.instability >= 1. || full,
    ))
}

/// Reactors with heat inputs (323, 324) are advanced by the heat network.
pub(crate) fn building_turn(block: i16) -> bool {
    matches!(block, 308..=316 | 320..=322)
}

pub(crate) fn update(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    t: DynamicTile,
    delta: f32,
    supply: f32,
) -> bool {
    if !matches!(t.block, 315 | 316) {
        return advance(w, out, t, delta, 0.);
    }
    let pos = t.position;
    let (changed, critical) = crate::network::buildings::reactor::advance(w, t, delta, supply);
    if critical && damage_building(w, pos, f32::MAX).is_some_and(|q| q.0) {
        if let Ok(frame) = encode_build_destroyed_frame(pos) {
            out.broadcast(frame);
        }
        return true;
    }
    changed
}

pub(crate) fn run(w: &DynamicWorld, out: &dyn FrameEmit, delta: f32) -> bool {
    let mut keys: Vec<_> = w
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter(|t| matches!(t.block,308..=314|320..=322))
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
        changed |= advance(w, out, t, delta, 0.);
    }
    changed
}

pub(crate) fn read_thermal(t: &mut DynamicTile, raw: &[u8], revision: u8) -> std::io::Result<()> {
    use crate::network::codec::Reads;
    let mut r = std::io::Cursor::new(raw);
    let mut s = Run {
        production: r.read_f()?,
        time: if revision > 0 { r.read_f()? } else { 0. },
        heat: r.read_f()?,
        ..Default::default()
    };
    if t.block == 323 {
        s.instability = r.read_f()?;
        s.warmup = r.read_f()?;
    }
    if t.block == 316 {
        s.warmup = s.heat;
    }
    if !s.valid(t.block) || !(0. ..=1.).contains(&s.warmup) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid reactor state",
        ));
    }
    t.output_liquid_amount = s.heat;
    t.transport_progress = s.warmup;
    t.production_progress = s.time.max(0.) * block_stats(t.block).fuel_duration;
    t.building_data = Some(Box::new(BuildingData::LiveGenerator(s)));
    Ok(())
}
