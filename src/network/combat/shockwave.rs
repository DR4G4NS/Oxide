//! ShockwaveTower samples power and cyanogen before charging. Once full,
//! it waits without consuming either resource, and uses the independent
//! interval timer to scan the bullet index only while it could operate.
use super::contacts;
use crate::{
    game::{building::SHOCKWAVE as SPEC, bullet_catalog::bullet_stats, within},
    network::{
        buildings::{base::set_liquid, construction::building_world_center, data::BuildingData},
        economy::stored_liquid_amount,
        outbound::FrameEmit,
        world::{DynamicTile, DynamicWorld},
    },
    state::game_state::GameState,
};
use serde::{Deserialize, Serialize};
#[cfg(test)]
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct Cycle {
    last_check: f32,
    supplied: bool,
    efficiency: f32,
    potential: f32,
}

impl Cycle {
    pub(crate) fn valid(self, block: i16) -> bool {
        block == SPEC.block
            && self.last_check.is_finite()
            && (0. ..=1.).contains(&self.potential)
            && (0. ..=self.potential).contains(&self.efficiency)
    }

    fn get(t: &DynamicTile) -> Self {
        match t.building_data.as_deref() {
            Some(BuildingData::Shockwave(c)) => *c,
            _ => Self::default(),
        }
    }

    fn store(self, t: &mut DynamicTile) {
        if let Some(BuildingData::Shockwave(c)) = t.building_data.as_deref_mut() {
            *c = self;
        } else {
            t.building_data = Some(Box::new(BuildingData::Shockwave(self)));
        }
    }
}

pub(crate) fn initialize(t: &mut DynamicTile, state: &GameState) {
    if t.block != SPEC.block || t.building_data.is_some() {
        return;
    }
    // Native save bodies omit this local clock. Preserve the partial
    // charge and cooldown in checkpoints written by older Oxide servers.
    if t.production_progress == 0. && t.transport_progress == 0. {
        t.production_progress = state.extras.destruction.lock().rand.next_float() * SPEC.reload;
    }
    Cycle::default().store(t);
}

pub(crate) fn efficiency(t: &DynamicTile) -> f32 {
    Cycle::get(t).efficiency
}
pub(crate) fn supplied(t: &DynamicTile) -> bool {
    if t.building_data.is_none() {
        return stored_liquid_amount(t, SPEC.liquid) > SPEC.rate * t.modifiers.time_scale * 1e-7;
    }
    Cycle::get(t).supplied
}
pub(crate) fn requests_power(t: &DynamicTile) -> bool {
    t.production_progress < SPEC.reload && supplied(t)
}

fn charge(t: &mut DynamicTile, power: f32, dt: f32, now: f32, cheat: bool) -> bool {
    let delta = dt * t.modifiers.time_scale;
    let mut c = Cycle::get(t);
    let available = stored_liquid_amount(t, SPEC.liquid);
    let liquid = if delta <= 1e-8 {
        0.
    } else {
        (available / (SPEC.rate * delta)).clamp(0., 1.)
    };
    c.supplied = cheat || (t.enabled && liquid > 1e-7);
    t.modifiers.power_ready = Some(c.supplied);
    c.potential = if !t.enabled {
        0.
    } else if cheat {
        1.
    } else {
        power.clamp(0., 1.).min(liquid)
    };
    c.efficiency = if t.production_progress < SPEC.reload {
        c.potential
    } else {
        0.
    };
    t.power_stored = power;
    let work = delta * c.efficiency;
    if !cheat && c.efficiency > 0. {
        set_liquid(t, SPEC.liquid, available - SPEC.rate * work);
    }
    t.production_progress += work;
    let ready = c.potential > 0.
        && t.production_progress >= SPEC.reload
        && (now - c.last_check >= SPEC.interval || now < c.last_check);
    if ready {
        c.last_check = now;
    }
    c.store(t);
    ready
}

fn candidates(world: &DynamicWorld, team: u8, at: (f32, f32)) -> Vec<i32> {
    if world.projectiles.is_empty() {
        return vec![];
    }
    contacts::order(world)
        .iter()
        .filter_map(|e| {
            let shot = contacts::lookup(world, e.value)?;
            let (x, y) = shot.at;
            let reach = SPEC.range + e.size * 0.5;
            (shot.team != team
                && bullet_stats(shot.kind)?.hittable
                && (x - at.0).abs() < reach
                && (y - at.1).abs() < reach
                && within(at.0, at.1, x, y, SPEC.range + 1.))
            .then_some(e.value)
        })
        .collect()
}

#[cfg(test)]
pub(crate) fn advance(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    dt: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    let mut towers: Vec<_> = world
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter(|t| t.block == SPEC.block)
        .map(|t| (t.generation, t.position))
        .collect();
    towers.sort_unstable();
    let mut changed = false;
    for (generation, key) in towers {
        let Some(t) = world
            .tiles
            .get(&key)
            .filter(|t| t.block == SPEC.block && t.generation == generation)
            .map(|t| t.clone())
        else {
            continue;
        };
        changed |= update(world, out, t, dt, power.get(&key).copied().unwrap_or(0.));
    }
    changed
}

pub(crate) fn update(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    mut t: DynamicTile,
    dt: f32,
    energy: f32,
) -> bool {
    let key = t.position;
    let generation = t.generation;
    let at = building_world_center(key, t.block);
    let targets = sample(world, &mut t, dt, energy, at);
    if let Some(mut live) = world
        .tiles
        .get_mut(&key)
        .filter(|p| p.block == SPEC.block && p.generation == generation)
    {
        *live = t;
    } else {
        return false;
    }
    hit(world, out, targets);
    true
}

pub(crate) fn in_flight(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    t: &mut DynamicTile,
    dt: f32,
    at: (f32, f32),
) -> f32 {
    let targets = sample(world, t, dt, t.power_stored, at);
    hit(world, out, targets);
    efficiency(t)
}

fn sample(
    world: &DynamicWorld,
    t: &mut DynamicTile,
    dt: f32,
    energy: f32,
    at: (f32, f32),
) -> Vec<i32> {
    let now = *world.game_state.simulation_time.read();
    initialize(t, &world.game_state);
    let cheat = world.wave_rules.read().team_rule(t.team).cheat;
    let check = charge(t, energy, dt, now, cheat);
    let targets = if check {
        candidates(world, t.team, at)
    } else {
        vec![]
    };
    if !targets.is_empty() {
        t.production_progress = 0.;
        t.transport_progress = 1.;
    }
    t.transport_progress = (t.transport_progress - dt / SPEC.reload * SPEC.cooldown).clamp(0., 1.);
    targets
}

fn hit(world: &DynamicWorld, out: &dyn FrameEmit, targets: Vec<i32>) {
    if !targets.is_empty() {
        world.game_state.extras.destruction.lock().rand.next_float();
        let damage = SPEC
            .damage
            .min(SPEC.damage * SPEC.falloff / targets.len() as f32);
        for id in targets {
            contacts::damage(world, out, id, damage);
        }
    }
}

#[cfg(test)]
mod tests;
