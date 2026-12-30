//! A unit block samples its inputs once, in the live building order. The
//! reconstructor's request is latched by updateTile, so the arrival and
//! departure frames do not necessarily match the type on the platform.
use super::*;
pub(in crate::network::economy) mod airborne;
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

/// Read rules, technology and supply before borrowing the building. A
/// carried machine can share its old tile index with a different factory.
struct Cycle {
    delta: f32,
    speed: f32,
    efficiency: f32,
    cost: f32,
    operation: Operation,
}

enum Operation {
    Make {
        plan: Option<UnitFactoryPlan>,
        banned: bool,
    },
    Upgrade {
        recipe: ReconstructorRecipe,
        kind: Option<i16>,
        remaining: Option<f32>,
    },
}

enum Step {
    Wait(bool),
    Depart(bool),
    Finish {
        kind: i16,
        items: &'static [(i16, i32)],
    },
}

impl Cycle {
    // A conveyor can invoke just the production step between two
    // complete building updates. In that case the last consumption
    // sample remains in effect, even for a rejected cargo offer.
    fn sample(w: &DynamicWorld, t: &DynamicTile, dt: f32, power: Option<f32>) -> Self {
        let demand = power.is_some() && unit_power_request(w, t);
        let rules = w.wave_rules.read();
        let delta = dt.max(0.) * t.modifiers.time_scale;
        let cheat = rules.team_rule(t.team).cheat;
        let cost = rules.unit_cost_multiplier.max(0.)
            * rules.team_rule(t.team).unit_cost_multiplier.max(0.);
        let speed = rules.unit_build_speed_for(t.team).max(0.);
        let mut efficiency = match power {
            None => t.modifiers.base_efficiency.unwrap_or_default(),
            Some(_) if !demand => 0.,
            Some(_) if cheat => 1.,
            Some(supply) if stocked(t, &rules, delta) => supply.clamp(0., 1.),
            Some(_) => 0.,
        };

        let operation = if let Some(recipe) = reconstructor_recipe(t.block) {
            // Held units use the host's current research. Admission of
            // new units applies the output ban separately.
            let kind = match t.payload.as_deref() {
                Some(CarriedPayload::Unit(unit)) => {
                    technology::held_upgrade(Some(w), &rules, t, unit.unit_type)
                }
                _ => None,
            };
            let needed = recipe.liquid_rate * delta * cost;
            let remaining = if power.is_some() && needed > 0. && !cheat {
                let available = stored_liquid_amount(t, recipe.liquid_id);
                efficiency = efficiency.min((available / needed).clamp(0., 1.));
                (efficiency > 0.)
                    .then(|| (available - recipe.liquid_rate * (delta * efficiency) * cost).max(0.))
            } else {
                None
            };
            Operation::Upgrade {
                recipe,
                kind,
                remaining,
            }
        } else {
            let config: &[u8] = if matches!(t.block, 386..=388) {
                &[]
            } else {
                &t.config
            };
            let plan = unit_factory_recipe(t.block, config);
            let banned = plan
                .as_ref()
                .is_some_and(|p| rules.unit_banned(p.unit_type));
            Operation::Make { plan, banned }
        };
        Self {
            delta,
            speed,
            efficiency,
            cost,
            operation,
        }
    }

    fn advance(&self, t: &mut DynamicTile, center: (f32, f32)) -> Step {
        let mut changed = t.modifiers.base_efficiency.unwrap_or_default() != self.efficiency;
        t.modifiers.base_efficiency = Some(self.efficiency);
        let work = self.delta * self.efficiency * self.speed;
        match &self.operation {
            Operation::Upgrade {
                recipe,
                kind,
                remaining,
            } => {
                changed |= t.modifiers.constructing != kind.is_some();
                t.modifiers.constructing = kind.is_some();
                if recipe.liquid_id >= 0 {
                    // Keep this sample readable for revision-15 checkpoints.
                    t.payload_progress = self.efficiency;
                    if let Some(amount) = *remaining {
                        set_crafter_liquid(t, recipe.liquid_id, amount);
                        changed = true;
                    }
                }
                let Some(kind) = *kind else {
                    return Step::Depart(changed);
                };
                if move_in_at(t, self.delta, center) {
                    t.production_progress += work;
                    if t.production_progress >= recipe.build_time {
                        return Step::Finish {
                            kind,
                            items: recipe.items,
                        };
                    }
                }
                Step::Wait(true)
            }
            Operation::Make { plan, banned } => {
                // Fixed fabricators restore plan zero during updateTile.
                // A configurable factory stays deselected after a ban.
                if matches!(t.block, 386..=388) && factory_plan_deselected(&t.config) {
                    t.config.clear();
                    changed = true;
                }
                let Some(plan) = plan.as_ref().filter(|_| t.payload.is_none()) else {
                    changed |= t.production_progress != 0.;
                    t.production_progress = 0.;
                    return Step::Depart(changed);
                };
                t.production_progress += work;
                if *banned {
                    t.config = factory_plan_config(-1);
                    return Step::Wait(true);
                }
                if t.production_progress >= plan.build_time {
                    Step::Finish {
                        kind: plan.unit_type,
                        items: plan.requirements,
                    }
                } else {
                    Step::Wait(changed || self.efficiency > 0.)
                }
            }
        }
    }

    fn store(&self, t: &mut DynamicTile, unit: EnemyUnit, items: &[(i16, i32)]) {
        for &(id, amount) in items {
            let due = (amount as f32 * self.cost).round() as i32;
            let n = inventory_count(&t.inventory, id).min(due);
            if n > 0 {
                inventory_remove(&mut t.inventory, id, n);
            }
        }
        t.production_progress %= 1.;
        if matches!(self.operation, Operation::Upgrade { .. }) {
            t.stored_amount = i32::from(unit.unit_type) + 1;
        } else {
            t.payload_accum.clear();
        }
        t.payload = Some(Box::new(CarriedPayload::Unit(unit)));
    }
}

pub(crate) fn unit_production_turn(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    t: DynamicTile,
    dt: f32,
    power: f32,
) -> bool {
    if airborne::refresh_placed(w, &t) {
        return true;
    }
    produce(w, out, t, dt, Some(power))
}

pub(crate) fn production_before_offer(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    t: DynamicTile,
    dt: f32,
) -> bool {
    produce(w, out, t, dt, None)
}

fn produce(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    t: DynamicTile,
    dt: f32,
    power: Option<f32>,
) -> bool {
    let key = t.position;
    let cycle = Cycle::sample(w, &t, dt, power);
    let step = {
        let Some(mut live) = w
            .tiles
            .get_mut(&key)
            .filter(|v| v.identity() == t.identity())
        else {
            return false;
        };
        cycle.advance(&mut live, building_center(t.position, t.block))
    };
    match step {
        Step::Wait(changed) => changed,
        Step::Depart(changed) => changed | move_out_payload(w, out, key, cycle.delta),
        Step::Finish { kind, items } => {
            if let Some(unit) = create_unit_for_block(w, &t, kind) {
                if let Some(mut live) = w
                    .tiles
                    .get_mut(&key)
                    .filter(|v| v.identity() == t.identity())
                {
                    cycle.store(&mut live, unit, items);
                }
            }
            true
        }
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
