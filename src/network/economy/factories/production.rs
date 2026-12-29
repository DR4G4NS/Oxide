//! A unit block samples its inputs once, in the live building order. The
//! reconstructor's request is latched by updateTile, so the arrival and
//! departure frames do not necessarily match the type on the platform.
use super::*;
use crate::network::{
    outbound::FrameEmit,
    wire::tile_config::{factory_plan_config, factory_plan_deselected},
};

pub(crate) fn unit_power_request(w: &DynamicWorld, t: &DynamicTile) -> bool {
    let tick = *w.game_state.simulation_time.read();
    t.enabled
        && w.wave_rules
            .read_recursive()
            .activate_unit_factories(t.team, tick)
        && if reconstructor_recipe(t.block).is_some() {
            t.modifiers.constructing
        } else {
            t.payload.is_none() && unit_factory_recipe(t.block, &t.config).is_some()
        }
}

fn finish(
    w: &DynamicWorld,
    t: &DynamicTile,
    kind: i16,
    requirements: &[(i16, i32)],
    cost: f32,
    upgrade: bool,
) {
    let Some(unit) = create_unit_for_block(w, t, kind) else {
        return;
    };
    if let Some(mut live) = w.tiles.get_mut(&t.position) {
        for &(id, amount) in requirements {
            let due = (amount as f32 * cost).round() as i32;
            let n = inventory_count(&live.inventory, id).min(due);
            if n > 0 {
                inventory_remove(&mut live.inventory, id, n);
            }
        }
        live.production_progress %= 1.;
        if upgrade {
            live.stored_amount = i32::from(kind) + 1;
        } else {
            live.payload_accum.clear();
        }
        live.payload = Some(Box::new(CarriedPayload::Unit(unit)));
    }
}

pub(crate) fn unit_production_turn(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    t: DynamicTile,
    dt: f32,
    power: f32,
) -> bool {
    let key = t.position;
    let demand = unit_power_request(w, &t);
    let rules = w.wave_rules.read();
    let delta = dt.max(0.) * t.modifiers.time_scale;
    let cheat = rules.team_rule(t.team).cheat;
    let cost =
        rules.unit_cost_multiplier.max(0.) * rules.team_rule(t.team).unit_cost_multiplier.max(0.);
    let speed = rules.unit_build_speed_for(t.team).max(0.);
    let mut efficiency = if !demand {
        0.
    } else if cheat {
        1.
    } else if stocked(&t, &rules, delta) {
        power.clamp(0., 1.)
    } else {
        0.
    };

    if let Some(recipe) = reconstructor_recipe(t.block) {
        // Eligibility changes with the input type and host research.
        // Admission of a new payload checks the output ban separately.
        let upgrade = match t.payload.as_deref() {
            Some(CarriedPayload::Unit(unit)) => {
                technology::held_upgrade(Some(w), &rules, &t, unit.unit_type)
            }
            _ => None,
        };
        drop(rules);
        let liquid = recipe.liquid_id;
        let available = stored_liquid_amount(&t, liquid);
        let needed = recipe.liquid_rate * delta * cost;
        if needed > 0. && !cheat {
            efficiency = efficiency.min((available / needed).clamp(0., 1.));
        }
        let mut changed = t.modifiers.constructing != upgrade.is_some()
            || t.modifiers.base_efficiency.unwrap_or_default() != efficiency;
        let Some(mut live) = w.tiles.get_mut(&key) else {
            return false;
        };
        live.modifiers.constructing = upgrade.is_some();
        live.modifiers.base_efficiency = Some(efficiency);
        let work = delta * efficiency;
        if liquid >= 0 {
            // Keep the old sample readable for revision-15 checkpoints.
            live.payload_progress = efficiency;
            if work > 0. && !cheat {
                let remaining = (available - recipe.liquid_rate * work * cost).max(0.);
                set_crafter_liquid(&mut live, liquid, remaining);
                changed = true;
            }
        }
        let Some(kind) = upgrade else {
            drop(live);
            return changed | move_out_payload(w, out, key, delta);
        };
        if apply_move_in(&mut live, delta) {
            live.production_progress += work * speed;
            if live.production_progress >= recipe.build_time {
                drop(live);
                finish(w, &t, kind, recipe.items, cost, true);
            }
        }
        return true;
    }

    // Single-plan fabricators restore plan zero during updateTile. A
    // configurable factory stays deselected when a ban is lifted.
    let fixed = matches!(t.block, 386..=388);
    let config: &[u8] = if fixed { &[] } else { &t.config };
    let plan = unit_factory_recipe(t.block, config);
    let banned = plan
        .as_ref()
        .is_some_and(|p| rules.unit_banned(p.unit_type));
    drop(rules);
    let Some(mut live) = w.tiles.get_mut(&key) else {
        return false;
    };
    let mut changed = t.modifiers.base_efficiency.unwrap_or_default() != efficiency;
    live.modifiers.base_efficiency = Some(efficiency);
    if fixed && factory_plan_deselected(&t.config) {
        live.config.clear();
        changed = true;
    }
    let Some(plan) = plan.filter(|_| t.payload.is_none()) else {
        changed |= live.production_progress != 0.;
        live.production_progress = 0.;
        drop(live);
        return changed | move_out_payload(w, out, key, delta);
    };
    live.production_progress += delta * efficiency * speed;
    if banned {
        live.config = factory_plan_config(-1);
        return true;
    }
    if live.production_progress >= plan.build_time {
        drop(live);
        finish(w, &t, plan.unit_type, plan.requirements, cost, false);
        true
    } else {
        changed || efficiency > 0.
    }
}

#[cfg(test)]
fn simulate_selected(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    dt: f32,
    power: &HashMap<i32, f32>,
    upgrades: bool,
) -> bool {
    let keys: Vec<_> = w
        .tiles
        .iter()
        .filter(|t| {
            !t.modifiers.editor_placed
                && is_unit_payload_block(t.block)
                && reconstructor_recipe(t.block).is_some() == upgrades
        })
        .map(|t| t.position)
        .collect();
    let mut changed = false;
    for key in keys {
        let tile = w.tiles.get(&key).map(|t| t.clone());
        if let Some(t) = tile {
            changed |= unit_production_turn(w, out, t, dt, power.get(&key).copied().unwrap_or(0.));
        }
    }
    changed
}

#[cfg(test)]
pub(crate) fn simulate_unit_factories(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    dt: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    simulate_selected(w, out, dt, power, false)
}

#[cfg(test)]
pub(crate) fn simulate_reconstructors(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    dt: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    simulate_selected(w, out, dt, power, true)
}
