//! Unit repairs use the targets that survived the previous building pass
//! for their consumer check. Beams scan after healing. A tower refreshes
//! its list before healing, even on the first tick with an empty list.
use super::{building_heal_suppressed, lerp_delta, stored_liquid_amount};
use crate::{
    game::{
        angle_distance, arc_angle,
        building::{repair_station, RepairStats},
        content::{block_stats, liquid_stats},
        unit_types::unit_stats,
        within,
    },
    network::{
        buildings::{
            base,
            construction::building_world_center,
            data::BuildingData,
            snapshot::{write_liquid_module, write_power_module},
        },
        codec::Writes,
        units::nearby,
        world::{DynamicTile, DynamicWorld},
    },
    state::game_state::GameState,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct Target {
    id: i32,
    kind: i16,
    core: bool,
}

impl Target {
    fn injured(self, w: &DynamicWorld) -> Option<(f32, f32)> {
        let max = unit_stats(self.kind)?.health;
        if self.core {
            let p = w.players.get(&self.id)?;
            (!p.dead && p.health > 0. && p.health < max).then_some((p.x, p.y))
        } else {
            let u = w.enemies.get(&self.id)?;
            (u.unit_type == self.kind && u.health > 0. && u.health < max).then_some((u.x, u.y))
        }
    }

    fn heal(self, w: &DynamicWorld, amount: f32) {
        let Some(stats) = unit_stats(self.kind) else {
            return;
        };
        if self.core {
            if let Some(mut p) = w
                .players
                .get_mut(&self.id)
                .filter(|p| !p.dead && p.health > 0.)
            {
                p.health = (p.health + amount).min(stats.health);
            }
        } else if let Some(mut u) = w
            .enemies
            .get_mut(&self.id)
            .filter(|u| u.unit_type == self.kind && u.health > 0.)
        {
            u.health = (u.health + amount).min(stats.health);
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Cycle {
    targets: Vec<Target>,
    scan: f32,
    strength: f32,
    progress: f32,
    supplied: bool,
    potential: f32,
    efficiency: f32,
    optional: f32,
}

impl Cycle {
    pub(crate) fn valid(&self, block: i16) -> bool {
        repair_station(block).is_some_and(|s| {
            (s.liquid >= 0 || self.targets.len() <= 1)
                && self.targets.iter().all(|u| unit_stats(u.kind).is_some())
                && self.scan.is_finite()
                && self.scan >= 0.
                && self.progress.is_finite()
                && self.progress >= 0.
                && (0. ..=1.).contains(&self.strength)
                && (0. ..=1.).contains(&self.potential)
                && (0. ..=self.potential).contains(&self.efficiency)
                && (0. ..=self.efficiency).contains(&self.optional)
        })
    }

    fn get(t: &DynamicTile) -> Option<&Self> {
        if let Some(BuildingData::Repair(c)) = t.building_data.as_deref() {
            Some(c)
        } else {
            None
        }
    }

    fn select(&mut self, w: &DynamicWorld, t: &DynamicTile, s: &RepairStats, center: (f32, f32)) {
        self.targets.clear();
        let (x, y) = center;
        let entries = nearby::allied_health(w, t.team);
        let mut best = f32::INFINITY;
        for u in nearby::order(w, entries) {
            let h = u.value;
            if h.hp >= h.max - 0.001 || !within(x, y, u.x, u.y, s.radius + u.size * 0.5) {
                continue;
            }
            if s.liquid < 0 {
                let (dx, dy) = (u.x - x, u.y - y);
                let d = dx * dx + dy * dy;
                if d >= best {
                    continue;
                }
                best = d;
                self.targets.clear();
            }
            self.targets.push(Target {
                id: h.id,
                core: h.core,
                kind: h.kind,
            });
        }
    }

    fn consume(&mut self, t: &mut DynamicTile, s: &RepairStats, dt: f32, cheat: bool) {
        let scale = t.modifiers.time_scale;
        let amount = s.rate * (dt * scale);
        let accepts =
            |id: i16| (0..32).contains(&id) && block_stats(t.block).liquid_filter & (1 << id) != 0;
        let liquid = if s.liquid >= 0 {
            s.liquid
        } else if s.coolant > 0. {
            std::iter::once(t.stored_liquid)
                .chain(0..32)
                .find(|&id| accepts(id) && stored_liquid_amount(t, id) > 0.)
                .unwrap_or(-1)
        } else {
            -1
        };
        let available = if liquid >= 0 {
            stored_liquid_amount(t, liquid)
        } else {
            0.
        };
        let fraction = if s.rate == 0. {
            1.
        } else if dt * scale <= 1e-8 {
            0.
        } else {
            (available / amount).min(1.)
        };
        self.supplied = cheat || t.enabled && (s.liquid < 0 || fraction > 1e-7);
        self.potential = if !t.enabled {
            0.
        } else if cheat {
            1.
        } else if s.liquid >= 0 {
            t.power_stored.min(fraction)
        } else {
            t.power_stored
        };
        self.efficiency = if self.targets.is_empty() {
            0.
        } else {
            self.potential
        };
        self.optional = if cheat {
            self.efficiency
        } else {
            self.efficiency.min(fraction)
        };
        if !cheat && liquid >= 0 && self.efficiency > 0. && available > 0. {
            let consumed = s.rate * (self.efficiency * (dt * scale));
            base::set_liquid(t, liquid, (available - consumed).max(0.));
        }
    }

    fn beam(
        &mut self,
        w: &DynamicWorld,
        t: &mut DynamicTile,
        s: &RepairStats,
        dt: f32,
        center: (f32, f32),
    ) {
        let (x, y) = center;
        let aim = self.targets.first().and_then(|u| {
            let (tx, ty) = u.injured(w)?;
            let (dx, dy) = (tx - x, ty - y);
            let edge =
                (dx * dx + dy * dy).sqrt() - crate::network::combat::unit_hit_size(u.kind) * 0.5;
            (edge <= s.radius).then_some((*u, arc_angle(dx, dy)))
        });
        let mut active = false;
        if let Some((target, angle)) = aim {
            if self.efficiency > 0. {
                let rot = t.mass_driver_rotation;
                if angle_distance(angle, rot) < 30. {
                    active = true;
                    let boost = if s.coolant > 0. {
                        let capacity =
                            liquid_stats(t.stored_liquid).map_or(0.4, |l| l.heat_capacity);
                        1. + capacity * s.coolant * self.optional
                    } else {
                        1.
                    };
                    let elapsed = self.efficiency * (dt * t.modifiers.time_scale);
                    target.heal(w, s.heal * self.strength * elapsed * boost);
                }
                let turn = (angle - rot + 360. + 180.) % 360. - 180.;
                let fraction = (0.5 * self.efficiency * t.modifiers.time_scale * dt).clamp(0., 1.);
                t.mass_driver_rotation = (rot + turn * fraction + 360.) % 360.;
            }
        } else {
            self.targets.clear();
        }
        self.strength = lerp_delta(self.strength, f32::from(active), 0.08 * dt, dt);
        let now = *w.game_state.simulation_time.read();
        if now - self.scan >= s.refresh || now < self.scan {
            self.scan = now;
            self.select(w, t, s, center);
        }
    }

    fn tower(
        &mut self,
        w: &DynamicWorld,
        t: &DynamicTile,
        s: &RepairStats,
        dt: f32,
        center: (f32, f32),
    ) {
        if self.potential > 0. {
            self.scan += dt;
            if self.scan >= s.refresh {
                self.scan = 0.;
                self.select(w, t, s, center);
            }
        }
        if t.modifiers.carried.is_none() && building_heal_suppressed(w, t.position, t.block) {
            self.strength = 0.;
            return;
        }
        let mut active = false;
        if self.efficiency > 0. {
            let amount = s.heal * (self.efficiency * (dt * t.modifiers.time_scale));
            for target in &self.targets {
                if target.injured(w).is_some() {
                    target.heal(w, amount);
                    active = true;
                }
            }
        }
        self.strength = lerp_delta(
            self.strength,
            if active { self.efficiency } else { 0. },
            0.08,
            dt,
        );
        self.progress += dt / s.period;
    }
}

pub(crate) fn initialize(t: &mut DynamicTile, game: &GameState) {
    if let Some(s) = repair_station(t.block) {
        let mut c = Cycle::default();
        if s.liquid >= 0 {
            c.scan = game.extras.destruction.lock().rand.next_float() * s.refresh;
        } else {
            t.mass_driver_rotation = 90.;
        }
        t.building_data = Some(Box::new(BuildingData::Repair(c)));
    }
}

pub(crate) fn efficiency(t: &DynamicTile) -> f32 {
    Cycle::get(t).map_or(0., |c| c.efficiency)
}
/// Strategic target selection excludes BlockStatus.noInput. A beam
/// with no potential power reports that status even while disabled.
/// The tower uses the normal consumer check, including its idle state.
pub(crate) fn targetable(t: &DynamicTile, tick: f64) -> bool {
    let cycle = Cycle::get(t);
    if matches!(t.block, 384 | 385) && cycle.is_none_or(|c| c.potential <= 0.01) {
        return false;
    }
    !t.enabled
        || cycle
            .is_none_or(|c| c.targets.is_empty() || (tick / 30.).fract() < f64::from(c.efficiency))
}

pub(crate) fn supplied(t: &DynamicTile) -> bool {
    Cycle::get(t).is_none_or(|c| c.supplied)
}
pub(crate) fn requests_power(t: &DynamicTile) -> bool {
    Cycle::get(t).is_some_and(|c| !c.targets.is_empty() && c.supplied)
}

#[cfg(test)]
pub(crate) fn advance(world: &DynamicWorld, dt: f32, power: &HashMap<i32, f32>) -> bool {
    let mut keys: Vec<_> = world
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter_map(|t| repair_station(t.block).map(|s| (t.generation, t.position, s)))
        .collect();
    if keys.is_empty() {
        return false;
    }
    {
        let group = world.game_state.extras.buildings.lock();
        keys.sort_unstable_by_key(|&(g, k, _)| (group.slot(k, g).unwrap_or(usize::MAX), g, k));
    }
    for (generation, key, s) in keys {
        let Some(t) = world
            .tiles
            .get(&key)
            .filter(|t| t.block == s.block && t.generation == generation)
            .map(|t| t.clone())
        else {
            continue;
        };
        update(world, t, dt, power.get(&key).copied().unwrap_or(0.));
    }
    true
}

pub(crate) fn sample(
    world: &DynamicWorld,
    t: &mut DynamicTile,
    s: &RepairStats,
    dt: f32,
    center: (f32, f32),
) -> (f32, f32, bool) {
    let cheat = world.wave_rules.read().team_rule(t.team).cheat;
    let mut c = Cycle::get(t).cloned().unwrap_or_default();
    c.consume(t, s, dt, cheat);
    t.modifiers.power_ready = Some(c.supplied);
    if t.enabled || !block_stats(s.block).no_update_disabled {
        if s.liquid < 0 {
            c.beam(world, t, s, dt, center);
        } else {
            c.tower(world, t, s, dt, center);
        }
    }
    let sample = (c.efficiency, c.optional, c.supplied);
    t.building_data = Some(Box::new(BuildingData::Repair(c)));
    sample
}

pub(crate) fn update(world: &DynamicWorld, mut t: DynamicTile, dt: f32, energy: f32) -> bool {
    let Some(s) = repair_station(t.block) else {
        return false;
    };
    let key = t.position;
    let generation = t.generation;
    t.power_stored = energy.clamp(0., 1.);
    let center = building_world_center(t.position, t.block);
    sample(world, &mut t, s, dt, center);
    if let Some(mut live) = world
        .tiles
        .get_mut(&key)
        .filter(|b| b.generation == generation && b.block == s.block)
    {
        *live = t;
        return true;
    }
    false
}

pub(crate) fn write(
    out: &mut Vec<u8>,
    t: &DynamicTile,
    power: &HashMap<i32, f32>,
    s: &RepairStats,
) -> std::io::Result<()> {
    let (e, o) = Cycle::get(t).map_or((0., 0.), |c| (c.efficiency, c.optional));
    base::header(out, t, if s.capacity > 0. { 6 } else { 2 })?;
    write_power_module(
        out,
        t,
        power.get(&t.position).copied().unwrap_or(t.power_stored),
    )?;
    if s.capacity > 0. {
        write_liquid_module(out, t)?;
    }
    base::finish(out, t, (e * 255.) as u8, (o * 255.) as u8)?;
    if s.liquid < 0 {
        out.write_f(t.mass_driver_rotation)?;
    }
    Ok(())
}

pub(crate) fn read_tail(
    t: &mut DynamicTile,
    s: &RepairStats,
    revision: u8,
    extra: &[u8],
) -> std::io::Result<()> {
    let invalid = || {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid repair station heading",
        )
    };
    if s.liquid >= 0 || revision == 0 {
        if !extra.is_empty() {
            return Err(invalid());
        }
        if s.liquid < 0 {
            t.mass_driver_rotation = 90.;
        }
    } else {
        let heading = f32::from_be_bytes(extra.try_into().map_err(|_| invalid())?);
        if !heading.is_finite() {
            return Err(invalid());
        }
        t.mass_driver_rotation = heading;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
