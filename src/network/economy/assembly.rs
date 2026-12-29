//! Assembly uses a normalized progress accumulator. Keep the elapsed tick mirror
//! for older checkpoints and tools that set production_progress directly.
use super::erekir::{
    assembler_cost_multiplier, assembler_cyanogen_per_tick, assembler_plan, assembler_tier,
    output_occupied, AssemblerPlan,
};
use super::{can_create_unit, spawn_factory_unit, stored_liquid_amount, CYANOGEN_LIQUID};
use crate::network::{
    buildings::{base::set_liquid, data::BuildingData},
    economy::spec::inventory_add,
    outbound::FrameEmit,
    wire::encode::encode_assembler_unit_spawned_frame,
    world::{CarriedPayload, DynamicTile, DynamicWorld},
};
use serde::{Deserialize, Serialize};
#[cfg(test)]
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct Cycle {
    progress: f32,
    elapsed: f32,
    efficiency: f32,
    last_tier: i8,
    occupied: bool,
    supplied: bool,
}

impl Cycle {
    pub(crate) fn valid(self, block: i16) -> bool {
        matches!(block, 393..=395)
            && (0.0..=1.0).contains(&self.progress)
            && (0.0..=1.0).contains(&self.efficiency)
            && self.elapsed.is_finite()
            && self.elapsed >= 0.0
            && (-2..=1).contains(&self.last_tier)
    }

    fn get(tile: &DynamicTile) -> Option<Self> {
        match tile.building_data.as_deref() {
            Some(BuildingData::Assembler(c)) => Some(*c),
            _ => None,
        }
    }

    fn new(progress: f32, time: f32) -> Self {
        Self {
            progress,
            elapsed: progress * time,
            last_tier: -2,
            efficiency: 0.,
            occupied: false,
            supplied: true,
        }
    }

    fn save(mut self, tile: &mut DynamicTile, time: f32) {
        self.elapsed = self.progress * time;
        tile.production_progress = self.elapsed;
        match tile.building_data.as_deref_mut() {
            Some(BuildingData::Assembler(c)) => *c = self,
            _ => tile.building_data = Some(Box::new(BuildingData::Assembler(self))),
        }
    }

    pub(crate) fn load(tile: &mut DynamicTile, progress: f32, time: f32) {
        Self::new(progress, time).save(tile, time);
    }

    pub(crate) fn progress(tile: &DynamicTile, time: f32) -> f32 {
        Self::get(tile)
            .filter(|c| c.elapsed == tile.production_progress)
            .map_or_else(
                || (tile.production_progress / time).clamp(0., 1.),
                |c| c.progress,
            )
    }

    /// A native read fills readUnits first. The assembler resolves those
    /// IDs in the same update that selects its tier for the first time.
    pub(crate) fn pending_drones(tile: &DynamicTile) -> bool {
        Self::get(tile).is_some_and(|cycle| cycle.last_tier == -2)
    }

    pub(super) fn occupied(tile: &DynamicTile) -> bool {
        Self::get(tile).is_some_and(|c| c.occupied)
    }

    fn select(&mut self, tier: i8) {
        // On initial load modules can link one tick later than the assembler.
        // Wait for the first settled plan before resetting a changed recipe.
        if self.last_tier == -2 {
            self.last_tier = -1;
        } else {
            if self.last_tier >= 0 && self.last_tier != tier {
                self.progress = 0.;
            }
            self.last_tier = tier;
        }
    }
}

pub(crate) fn sample(tile: &DynamicTile) -> f32 {
    Cycle::get(tile).map_or(0., |c| c.efficiency)
}

pub(crate) fn progress(world: &DynamicWorld, tile: &DynamicTile) -> f32 {
    let tier = assembler_tier(world, tile).min(1);
    assembler_plan(tile.block, tier).map_or(0., |(_, time, _)| Cycle::progress(tile, time))
}

fn loaded(tile: &DynamicTile, plan: AssemblerPlan, cost: f32) -> bool {
    plan.2.iter().all(|(content, amount)| {
        let count = tile
            .payload_inventory
            .iter()
            .filter(|(id, _)| id == content)
            .fold(0i32, |n, (_, amount)| n.saturating_add((*amount).max(0)));
        count >= (*amount as f32 * cost).round() as i32
    })
}

fn eligible(world: &DynamicWorld, tile: &DynamicTile, plan: AssemblerPlan, stocked: bool) -> bool {
    if !tile.enabled || Cycle::occupied(tile) || !stocked {
        return false;
    }
    let tick = *world.game_state.simulation_time.read();
    let active = world
        .wave_rules
        .read()
        .activate_unit_factories(tile.team, tick);
    active && can_create_unit(world, tile.team, plan.0)
}

pub(super) fn supplied(w: &DynamicWorld, t: &DynamicTile, delta: f32) -> bool {
    if let Some(c) = Cycle::get(t) {
        return c.supplied;
    }
    let tier = assembler_tier(w, t).min(1);
    let cost = assembler_cost_multiplier(w, t.team);
    assembler_plan(t.block, tier).is_some_and(|plan| {
        loaded(t, plan, cost)
            && (cost == 0.
                || stored_liquid_amount(t, CYANOGEN_LIQUID)
                    > assembler_cyanogen_per_tick(t.block) * delta * cost * 1e-7)
    })
}

pub(super) fn requests_power(world: &DynamicWorld, tile: &DynamicTile) -> bool {
    if Cycle::get(tile).is_some_and(|c| !c.supplied) {
        return false;
    }
    let tier = assembler_tier(world, tile).min(1);
    assembler_plan(tile.block, tier).is_some_and(|plan| {
        let cost = assembler_cost_multiplier(world, tile.team);
        eligible(world, tile, plan, loaded(tile, plan, cost))
    })
}

// Depositing one payload varies the pitch even on a headless host.
pub(super) fn deposited(world: &DynamicWorld) {
    world.game_state.extras.destruction.lock().rand.next_float();
}

fn deliver(tile: &mut DynamicTile, delta: f32, occupied: bool) -> bool {
    if super::factories::apply_move_in(tile, delta) && !occupied {
        if let Some(payload) = tile.payload.take() {
            let content = match *payload {
                CarriedPayload::Unit(unit) => unit.unit_type,
                CarriedPayload::Build(build) => build.tile.block,
            };
            inventory_add(&mut tile.payload_inventory, content, 1);
            return true;
        }
    }
    false
}

pub(crate) fn update(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    tile: &DynamicTile,
    dt: f32,
    power: f32,
) -> bool {
    let assigned = super::repair::assign_drones(world, tile, dt, power);
    tick(world, out, tile, dt, power) || assigned
}

fn tick(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    snapshot: &DynamicTile,
    dt: f32,
    power: f32,
) -> bool {
    let tier = assembler_tier(world, snapshot).min(1);
    let Some(plan @ (unit, time, _)) = assembler_plan(snapshot.block, tier) else {
        return false;
    };
    let team = snapshot.team;
    let delta = dt.max(0.) * snapshot.modifiers.time_scale;
    let cost = assembler_cost_multiplier(world, team);
    let (speed, cheat) = {
        let rules = world.wave_rules.read();
        (
            rules.unit_build_speed_for(team).max(0.),
            rules.team_rule(team).cheat,
        )
    };
    let mut cycle = Cycle::get(snapshot).unwrap_or_else(|| Cycle::new(0., time));
    cycle.progress = Cycle::progress(snapshot, time);
    cycle.select(tier as i8);
    // Consumption sees the previous clearance result and the payloads already
    // deposited. New arrivals and the current clearance are sampled afterwards.
    let stocked = loaded(snapshot, plan, cost);
    let ready = eligible(world, snapshot, plan, stocked);
    let liquid = stored_liquid_amount(snapshot, CYANOGEN_LIQUID);
    let rate = assembler_cyanogen_per_tick(snapshot.block);
    let needed = rate * delta * cost;
    let fraction = if delta <= 1e-8 {
        0.
    } else if needed == 0. {
        1.
    } else {
        (liquid / needed).min(1.)
    };
    cycle.supplied = cheat || (snapshot.enabled && fraction > 1e-7 && stocked);
    cycle.efficiency = if !ready {
        0.
    } else if cheat {
        1.
    } else {
        power.clamp(0., 1.).min(fraction)
    };
    let edelta = cycle.efficiency * delta;
    let occupied = output_occupied(world, snapshot, tier);
    let drones = if cycle.efficiency > 0. && !occupied {
        super::repair::assembler_positioned_drone_fraction(world, snapshot)
    } else {
        0.
    };
    let complete;
    let arrived;
    {
        let Some(mut tile) = world.tiles.get_mut(&snapshot.position) else {
            return false;
        };
        if !cheat && cycle.efficiency > 0. {
            set_liquid(
                &mut tile,
                CYANOGEN_LIQUID,
                (liquid - rate * edelta * cost).max(0.),
            );
        }
        tile.modifiers.power_ready = Some(cycle.supplied);
        arrived = tile.payload.is_some() && deliver(&mut tile, delta, cycle.occupied);
        cycle.occupied = occupied;
        let running = !occupied && cycle.efficiency > 0.;
        if running {
            cycle.progress += edelta * speed * drones / time;
        }
        complete = running && cycle.progress >= 1.;
        if complete {
            cycle.progress = 0.;
            tile.payload_inventory.clear();
        }
        cycle.save(&mut tile, time);
    }
    if arrived {
        deposited(world);
    }
    if complete {
        spawn_factory_unit(world, out, snapshot, unit);
        if let Ok(frame) = encode_assembler_unit_spawned_frame(snapshot.position) {
            out.broadcast(frame);
        }
    }
    complete || snapshot.payload.is_some()
}

#[cfg(test)]
pub(crate) fn simulate_erekir_assemblers(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    delta_ticks: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    let mut keys: Vec<_> = world
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter(|t| matches!(t.block, 393..=395))
        .map(|t| (t.generation, t.position))
        .collect();
    keys.sort_unstable();
    let mut changed = super::erekir::simulate_assembler_module_payloads(world, delta_ticks, power);
    for (_, key) in keys {
        let snapshot = world.tiles.get(&key).map(|t| t.clone());
        if let Some(snapshot) = snapshot {
            changed |= tick(
                world,
                out,
                &snapshot,
                delta_ticks,
                power.get(&key).copied().unwrap_or(0.),
            );
        }
    }
    changed
}
