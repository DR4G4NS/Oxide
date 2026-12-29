//! ForceProjector consumption, shield geometry and incoming ordnance.
//! Bullet absorption is a building update, before projectile movement.
use crate::{
    game::{
        building::FORCE,
        bullet_catalog::bullet_stats,
        content::{block_stats, liquid_stats},
        inside_regular_polygon,
    },
    network::{
        buildings::{base::set_liquid, data::BuildingData},
        economy::{inventory_count, inventory_remove, lerp_delta, stored_liquid_amount},
        outbound::FrameEmit,
        units::nearby,
        world::{DynamicTile, DynamicWorld},
    },
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cycle {
    broken: bool,
    efficiency: f32,
    optional: f32,
    last_phase: f32,
}
impl Cycle {
    pub(crate) fn valid(self, block: i16) -> bool {
        block == FORCE.block
            && (0. ..=1.).contains(&self.efficiency)
            && (0. ..=self.efficiency).contains(&self.optional)
            && self.last_phase.is_finite()
    }
}

pub(crate) fn force_broken(t: &DynamicTile) -> bool {
    match t.building_data.as_deref() {
        Some(BuildingData::Force(c)) => c.broken,
        _ => t.config.first() == Some(&1),
    }
}

pub(crate) fn set_force_broken(t: &mut DynamicTile, broken: bool) {
    if let Some(BuildingData::Force(c)) = t.building_data.as_deref_mut() {
        c.broken = broken;
    } else {
        t.building_data = Some(Box::new(BuildingData::Force(Cycle {
            broken,
            ..Cycle::default()
        })));
    }
}

/// Older Oxide checkpoints stored the broken flag in the config tag
/// and elapsed booster time in the mass driver angle. The unmodified angle
/// (90 degrees) was also used by projectors that never had a booster.
pub(crate) fn restore_legacy(t: &mut DynamicTile, now: f32) {
    if t.block != FORCE.block || t.building_data.is_some() {
        return;
    }
    let mut c = Cycle {
        broken: force_broken(t),
        ..Cycle::default()
    };
    let elapsed = t.mass_driver_rotation;
    if elapsed != 90. && (0. ..FORCE.phase_period).contains(&elapsed) && elapsed > 0. {
        c.last_phase = now - elapsed / t.modifiers.time_scale;
    }
    t.config = vec![0];
    t.mass_driver_rotation = 90.;
    t.building_data = Some(Box::new(BuildingData::Force(c)));
}

fn coolant(t: &DynamicTile) -> Option<i16> {
    let filter = block_stats(t.block).liquid_filter;
    let available = |id: &i16| {
        (0..32).contains(id) && filter & (1_u32 << id) != 0 && stored_liquid_amount(t, *id) > 0.
    };
    std::iter::once(t.stored_liquid)
        .chain(0..32)
        .find(available)
}

fn consumption(t: &DynamicTile, status: f32, dt: f32, cheat: bool) -> (f32, f32) {
    if !t.enabled {
        return (0., 0.);
    }
    if cheat {
        return (1., 1.);
    }
    let efficiency = status.clamp(0., 1.);
    let optional = if inventory_count(&t.inventory, FORCE.phase_item) > 0 && dt > 1e-8 {
        coolant(t).map_or(0., |id| {
            (stored_liquid_amount(t, id) / (FORCE.coolant_rate * dt)).min(efficiency)
        })
    } else {
        0.
    };
    (efficiency, optional)
}

pub(crate) fn sample(t: &DynamicTile, power: f32) -> (f32, f32) {
    match t.building_data.as_deref() {
        Some(BuildingData::Force(c)) => (c.efficiency, c.optional),
        _ => consumption(t, power, 1., false),
    }
}

fn advance_cycle(w: &DynamicWorld, t: &mut DynamicTile, dt: f32, status: f32) {
    let mut cycle = match t.building_data.as_deref() {
        Some(BuildingData::Force(c)) => *c,
        _ => Cycle::default(),
    };
    t.power_stored = status;
    let scale = t.modifiers.time_scale;
    let delta = dt * scale;
    let cheat = w.wave_rules.read().team_rule(t.team).cheat;
    (cycle.efficiency, cycle.optional) = consumption(t, status, delta, cheat);
    let phase = inventory_count(&t.inventory, FORCE.phase_item) > 0;
    let mut broken = force_broken(t);
    t.output_liquid_amount = lerp_delta(t.output_liquid_amount, f32::from(phase), 0.1, dt);
    if phase && !broken {
        let time = *w.game_state.simulation_time.read();
        if time < cycle.last_phase || time - cycle.last_phase >= FORCE.phase_period / scale {
            cycle.last_phase = time;
            if cycle.efficiency > 0. {
                inventory_remove(&mut t.inventory, FORCE.phase_item, 1);
            }
        }
    }
    // Radius uses the previous warmup, even on the first powered frame.
    t.transport_progress = lerp_delta(
        t.transport_progress,
        if broken { 0. } else { t.ammo_units },
        0.05,
        dt,
    );
    {
        let mut state = w.game_state.extras.destruction.lock();
        let chance = f64::from(t.production_progress / FORCE.health * 0.1) * f64::from(dt);
        if f64::from(state.rand.next_float()) < chance {
            state.rand.next_float();
            state.rand.next_float();
        }
    }
    t.ammo_units = lerp_delta(t.ammo_units, cycle.efficiency, 0.1, dt);
    if t.production_progress > 0. {
        let mut rate = if broken {
            FORCE.broken_cooldown
        } else {
            FORCE.cooldown
        };
        let ed = delta * cycle.efficiency;
        if let Some(id) = coolant(t).filter(|_| ed > 1e-8) {
            let amount = stored_liquid_amount(t, id);
            set_liquid(t, id, (amount - FORCE.coolant_rate * ed).max(0.));
            let heat = liquid_stats(id).map_or(0.4, |l| l.heat_capacity);
            rate *= FORCE.coolant_boost * (1. + (heat - 0.4) * 0.9);
        }
        // A fractional negative remainder is retained in the sync body.
        t.production_progress -= delta * rate;
    }
    if broken && t.production_progress <= 0. {
        broken = false;
    }
    if !broken
        && t.production_progress >= FORCE.health + FORCE.phase_health * t.output_liquid_amount
    {
        broken = true;
        t.production_progress = FORCE.health;
    }
    cycle.broken = broken;
    t.building_data = Some(Box::new(BuildingData::Force(cycle)));
}

pub(crate) fn radius(t: &DynamicTile) -> f32 {
    (FORCE.radius + FORCE.phase_radius * t.output_liquid_amount) * t.transport_progress
}

pub(crate) fn remaining(t: &DynamicTile) -> f32 {
    if force_broken(t) {
        0.
    } else {
        (FORCE.health + FORCE.phase_health * t.output_liquid_amount - t.production_progress).max(0.)
    }
}

#[derive(Clone, Copy)]
struct Shield {
    position: i32,
    team: u8,
    generation: u64,
    radius: f32,
    center: (f32, f32),
}

impl Shield {
    fn of(t: &DynamicTile) -> Self {
        Self {
            position: t.position,
            team: t.team,
            generation: t.generation,
            radius: radius(t),
            center: super::building_center(t.position, t.block),
        }
    }
    fn contains(&self, point: (f32, f32)) -> bool {
        self.radius > 0.
            && inside_regular_polygon(self.center, self.radius, FORCE.sides, FORCE.rotation, point)
    }

    fn hit(&self, world: &DynamicWorld, damage: f32) -> bool {
        if let Some(mut t) = world.tiles.get_mut(&self.position).filter(|t| {
            t.block == FORCE.block && t.generation == self.generation && !force_broken(t)
        }) {
            t.production_progress += damage;
            return true;
        }
        false
    }

    fn intercept(
        &self,
        world: &DynamicWorld,
        out: &dyn FrameEmit,
        shots: &[nearby::Entry<i32>],
        mut apply: impl FnMut(f32),
    ) {
        if world.projectiles.is_empty() {
            return;
        }
        for e in shots {
            let Some(shot) = super::contacts::lookup(world, e.value) else {
                continue;
            };
            if shot.team == self.team || shot.absorbed || !self.contains(shot.at) {
                continue;
            }
            let Some(b) = bullet_stats(shot.kind).filter(|b| b.absorbable) else {
                continue;
            };
            let damage = shot.damage * b.shield_damage_multiplier;
            if let Some(p) = super::contacts::intercept(world, e.value, true) {
                super::projectiles::absorb(world, out, &p, shot.at);
            }
            // Hit pitch consumes RNG on a headless server.
            world.game_state.extras.destruction.lock().rand.next_float();
            apply(damage);
        }
    }
}

fn projectors(w: &DynamicWorld) -> Vec<Shield> {
    let mut list: Vec<_> = w
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter(|t| t.block == FORCE.block)
        .map(|t| Shield::of(&t))
        .collect();
    let group = w.game_state.extras.buildings.lock();
    list.sort_by_key(|s| {
        (
            group.slot(s.position, s.generation).unwrap_or(usize::MAX),
            s.generation,
            s.position,
        )
    });
    list
}

/// The first active enemy projector containing the blast absorbs this wave.
pub(crate) fn absorb_explosion(w: &DynamicWorld, team: u8, x: f32, y: f32, damage: f32) -> bool {
    projectors(w)
        .iter()
        .any(|s| s.team != team && s.contains((x, y)) && s.hit(w, damage * FORCE.crash_multiplier))
}

pub(crate) fn advance(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    dt: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    let shields = projectors(w);
    if shields.is_empty() {
        return false;
    }
    let shots = super::contacts::order(w);
    for s in shields {
        let tile = w
            .tiles
            .get(&s.position)
            .filter(|p| p.block == FORCE.block && p.generation == s.generation)
            .map(|p| p.clone());
        if let Some(t) = tile {
            step(
                w,
                out,
                t,
                dt,
                power.get(&s.position).copied().unwrap_or(0.),
                &shots,
            );
        }
    }
    true
}

pub(super) fn step(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    mut t: DynamicTile,
    dt: f32,
    status: f32,
    shots: &[nearby::Entry<i32>],
) -> bool {
    advance_cycle(w, &mut t, dt, status);
    let shield = Shield::of(&t);
    let active = !force_broken(&t) && shield.radius > 0.;
    if let Some(mut live) = w
        .tiles
        .get_mut(&t.position)
        .filter(|p| p.block == FORCE.block && p.generation == t.generation)
    {
        *live = t;
    } else {
        return false;
    }
    if active {
        shield.intercept(w, out, shots, |damage| {
            shield.hit(w, damage);
        });
    }
    true
}

/// Intercept at the carrier's current position and put damage back on
/// this payload, which has no entry in the tile table.
pub(crate) fn in_flight(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    t: &mut DynamicTile,
    dt: f32,
    center: (f32, f32),
) -> (f32, f32) {
    advance_cycle(w, t, dt, t.power_stored);
    let shield = Shield {
        center,
        ..Shield::of(t)
    };
    if !force_broken(t) && shield.radius > 0. && !w.projectiles.is_empty() {
        let shots = super::contacts::order(w);
        shield.intercept(w, out, &shots, |damage| t.production_progress += damage);
    }
    sample(t, t.power_stored)
}

pub(crate) mod base;

#[cfg(test)]
mod tests;
