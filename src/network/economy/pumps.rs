//! Each pump has independent tanks for its output and consumed liquid.
//! The oil extractor's item clock advances only during effective production.
use super::{
    attributes, inventory_count, inventory_remove, pump_floor_liquid, stored_liquid_amount,
};
use crate::{
    game::{content::block_stats, environment::environment, production::recipe},
    network::{
        buildings::{base::set_liquid, data::BuildingData},
        world::{DynamicTile, DynamicWorld},
    },
};

fn output(w: &DynamicWorld, t: &DynamicTile) -> Option<(i16, f32)> {
    let stats = block_stats(t.block);
    // A detached solid pump still runs the input clock. It has no
    // footprint to supply its output or to drain the former floor.
    if t.modifiers.carried.is_some() {
        return (stats.pump_liquid >= 0).then_some((stats.pump_liquid, 0.));
    }
    if stats.pump_liquid == -2 {
        return pump_floor_liquid(w, t);
    }
    if stats.pump_liquid < 0 {
        return None;
    }
    let e = environment(t.block);
    Some((
        stats.pump_liquid,
        (relative_rate(w, t) + attributes::ambient(w, e.attribute)).max(0.),
    ))
}

fn relative_rate(w: &DynamicWorld, t: &DynamicTile) -> f32 {
    let stats = block_stats(t.block);
    let spec = environment(t.block);
    let size = f32::from(stats.size);
    let mut solid = 0.;
    attributes::floors(w, t, |floor| {
        if !block_stats(floor).is_liquid {
            solid += spec.base / (size * size);
        }
    });
    let boost = attributes::sum(w, t, spec.attribute) / size / size;
    solid + boost
}

pub(crate) fn sense(w: &DynamicWorld, t: &DynamicTile) -> f32 {
    let Some(BuildingData::Pump { efficiency, .. }) = t.building_data.as_deref() else {
        return 0.;
    };
    let b = block_stats(t.block);
    if b.pump_liquid >= 0 {
        return relative_rate(w, t) * efficiency;
    }
    let (id, n) = current(w, t);
    if t.enabled && id >= 0 && n < b.liquid_capacity - 0.01 {
        *efficiency
    } else {
        0.
    }
}

pub(super) fn wants_output(w: &DynamicWorld, t: &DynamicTile) -> bool {
    let Some((id, _)) = output(w, t) else {
        return false;
    };
    stored_liquid_amount(t, id) < block_stats(t.block).liquid_capacity - 0.01
}

pub(super) fn requests_power(w: &DynamicWorld, t: &DynamicTile) -> bool {
    if !wants_output(w, t) {
        return false;
    }
    let inputs = recipe(t.block).expect("pump consumers");
    w.wave_rules.read().team_rule(t.team).cheat
        || inputs
            .items
            .iter()
            .all(|&(item, n)| inventory_count(&t.inventory, item) >= n)
            && inputs
                .liquids
                .iter()
                .all(|&(l, _)| stored_liquid_amount(t, l) > 0.)
}

pub(super) fn feed(t: &mut DynamicTile, id: i16, offer: f32) -> f32 {
    let b = block_stats(t.block);
    if !(0..32).contains(&id) || b.liquid_filter & (1 << id) == 0 {
        return 0.;
    }
    let stored = stored_liquid_amount(t, id);
    let accepted = offer.min(b.liquid_capacity - stored).max(0.);
    if accepted > 0. {
        set_liquid(t, id, stored + accepted);
    }
    accepted
}

pub(super) fn cycle(w: &DynamicWorld, t: &mut DynamicTile, delta: f32, power: f32) -> (f32, bool) {
    let Some(r) = recipe(t.block) else {
        return (0., false);
    };
    let stats = block_stats(t.block);
    let spec = environment(t.block);
    let (id, fraction) = output(w, t).unwrap_or((-1, 0.));
    let stored = stored_liquid_amount(t, id);
    let cheat = w.wave_rules.read().team_rule(t.team).cheat;
    let dt = delta * t.modifiers.time_scale;
    let mut efficiency = if stats.has_power && !cheat {
        power.clamp(0., 1.)
    } else {
        1.
    };
    if !t.enabled
        || id < 0
        || stored >= stats.liquid_capacity - 0.01
        || (!cheat
            && r.items
                .iter()
                .any(|&(id, n)| inventory_count(&t.inventory, id) < n))
    {
        efficiency = 0.;
    } else if !cheat {
        for &(l, amount) in &r.liquids {
            efficiency = if dt <= 0.00000001 {
                0.
            } else {
                efficiency.min(stored_liquid_amount(t, l) / (amount * dt))
            };
        }
    }
    let (last, mut warmup, mut accumulator) = match t.building_data.as_deref() {
        Some(BuildingData::Pump {
            efficiency,
            warmup,
            accumulator,
        }) => (*efficiency, *warmup, *accumulator),
        _ => (-1., 0., 0.),
    };
    if stats.has_power {
        t.power_stored = power.clamp(0., 1.);
    }
    let effective = dt * efficiency;
    let solid = stats.pump_liquid >= 0;
    let available = stats.liquid_capacity - stored;
    let amount = if solid {
        spec.pump_amount * dt * fraction * efficiency
    } else {
        fraction * spec.pump_amount * effective
    };
    let produced = amount.min(available).max(0.);
    if efficiency > 0. {
        if !cheat {
            for &(liquid, rate) in &r.liquids {
                let left = stored_liquid_amount(t, liquid) - rate * effective;
                set_liquid(t, liquid, left.max(0.));
            }
        }
        if spec.item_time > 0. {
            if accumulator >= spec.item_time {
                for &(item, n) in &r.items {
                    inventory_remove(&mut t.inventory, item, n);
                }
                accumulator -= spec.item_time;
            }
            accumulator += effective;
        }
        set_liquid(t, id, stored + produced);
        if solid {
            let chance = if t.block == 331 { 0.05 } else { 0.02 };
            let mut effects = w.game_state.extras.destruction.lock();
            if effects.rand.chance(f64::from(dt * chance)) {
                effects.rand.effect_position();
            }
        }
    }
    let old_warmup = warmup;
    if t.enabled || !stats.no_update_disabled {
        warmup = if solid {
            super::support::lerp_delta(warmup, f32::from(efficiency > 0.), 0.02, delta)
        } else if produced > 0.001 {
            (warmup + r.warmup * delta).min(1.)
        } else {
            (warmup - r.warmup * delta).max(0.)
        };
    }
    t.building_data = Some(Box::new(BuildingData::Pump {
        efficiency,
        warmup,
        accumulator,
    }));
    (
        efficiency,
        efficiency > 0. || last != efficiency || old_warmup != warmup,
    )
}

/// Selecting the last received liquid here can cause a pump to export its own fuel.
pub(super) fn current(w: &DynamicWorld, t: &DynamicTile) -> (i16, f32) {
    let id = match block_stats(t.block).pump_liquid {
        -2 => pump_floor_liquid(w, t).map_or(-1, |pair| pair.0),
        fixed => fixed,
    };
    (id, stored_liquid_amount(t, id))
}
