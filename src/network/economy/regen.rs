//! Regeneration uses the previous scan to gate consumers. The first tower
//! that runs without suppression commits all pending repairs. Later towers
//! submit to the same table for the next frame, with one maximum per cell.
use super::{building_heal_suppressed, inventory_count, inventory_remove, stored_liquid_amount};
use crate::{
    game::{
        building::REGEN as SPEC,
        content::{block_health, block_placement, block_size},
    },
    network::{
        buildings::{
            base::set_liquid,
            construction::{base_origin, building_world_center, dynamic_at},
            data::BuildingData,
            snapshot::{dynamic_tile_health, is_core_block},
        },
        combat::heal_core_at,
        outbound::FrameEmit,
        units::{
            mining::heal_direct,
            nearby::{Entry, Index},
        },
        wire::encode::encode_build_health_update_frame,
        world::{core_team_at_position, team_core_snapshot, DynamicTile, DynamicWorld},
    },
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub(crate) const REGEN_PROJECTOR_BLOCK: i16 = SPEC.block;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct Cycle {
    targets: bool,
    healed: bool,
    supplied: bool,
    potential: f32,
    efficiency: f32,
    optional: f32,
}
impl Cycle {
    pub(crate) fn valid(self, block: i16) -> bool {
        block == SPEC.block
            && (0. ..=1.).contains(&self.potential)
            && (0. ..=self.potential).contains(&self.efficiency)
            && (0. ..=self.efficiency).contains(&self.optional)
    }
    fn get(t: &DynamicTile) -> Self {
        match t.building_data.as_deref() {
            Some(BuildingData::Regen(c)) => *c,
            _ => Self::default(),
        }
    }
    fn store(self, t: &mut DynamicTile) {
        if let Some(BuildingData::Regen(c)) = t.building_data.as_deref_mut() {
            *c = self;
        } else {
            t.building_data = Some(Box::new(BuildingData::Regen(self)));
        }
    }

    fn consume(&mut self, t: &mut DynamicTile, power: f32, dt: f32, cheat: bool) -> f32 {
        t.power_stored = power;
        let delta = dt * t.modifiers.time_scale;
        let available = stored_liquid_amount(t, SPEC.liquid);
        let liquid = if delta <= 1e-8 {
            0.
        } else {
            (available / (SPEC.rate * delta)).clamp(0., 1.)
        };
        self.supplied = cheat || t.enabled && liquid > 1e-7;
        self.potential = if !t.enabled {
            0.
        } else if cheat {
            1.
        } else {
            liquid.min(power.clamp(0., 1.))
        };
        self.efficiency = if self.targets { self.potential } else { 0. };
        self.optional = if cheat || inventory_count(&t.inventory, SPEC.item) >= SPEC.amount {
            self.efficiency
        } else {
            0.
        };
        let work = delta * self.efficiency;
        if !cheat && self.efficiency > 0. {
            set_liquid(t, SPEC.liquid, available - SPEC.rate * work);
        }

        let step = (1. / 70.) * dt;
        t.transport_progress += (f32::from(self.healed) - t.transport_progress).clamp(-step, step);
        t.ammo_units += t.transport_progress * dt;
        self.healed = false;
        self.targets = false;
        work
    }
}

pub(crate) fn sample(t: &DynamicTile) -> (f32, f32) {
    let c = Cycle::get(t);
    (c.efficiency, c.optional)
}
pub(crate) fn supplied(t: &DynamicTile) -> bool {
    Cycle::get(t).supplied
}
pub(crate) fn requests_power(t: &DynamicTile) -> bool {
    let c = Cycle::get(t);
    c.targets && c.supplied
}

type Building = Entry<(i32, i16)>;
struct Targets {
    entries: Vec<Building>,
    index: Index,
}

impl Targets {
    fn new(w: &DynamicWorld, team: u8) -> Self {
        // Maps may mirror the same origin in both building registries.
        let mut found: HashMap<_, _> = w
            .tiles
            .iter()
            .filter(|t| t.team == team && t.block > 0)
            .map(|t| (t.position, (t.generation, t.block)))
            .collect();
        let base: Vec<_> = w
            .base_buildings
            .iter()
            .filter(|b| b.team == team && b.block > 0)
            .map(|b| (b.position, b.block))
            .collect();
        for (pos, block) in base {
            if !w.tiles.contains_key(&pos) {
                found.insert(pos, (0, block));
            }
        }
        let cores = team_core_snapshot(w, team);
        if cores.is_empty() && team == 1 && *w.game_state.core_health.read() > 0. {
            found.entry(w.core_position).or_insert((0, 339));
        }
        for c in cores {
            found.entry(c.position).or_insert((0, c.block));
        }
        let mut buildings: Vec<_> = found
            .into_iter()
            .map(|(pos, (generation, block))| (generation, pos, block))
            .collect();
        buildings.sort_unstable();
        let entries: Vec<_> = buildings
            .into_iter()
            .map(|(_, pos, block)| {
                let (x, y) = building_world_center(pos, block);
                Entry {
                    x,
                    y,
                    size: f32::from(block_size(block)) * 8.,
                    value: (pos, block),
                }
            })
            .collect();
        let index = Index::buildings(w, &entries);
        Self { entries, index }
    }

    fn submit(
        &self,
        w: &DynamicWorld,
        t: &mut DynamicTile,
        c: &mut Cycle,
        work: f32,
        dt: f32,
        pending: &mut HashMap<i32, f32>,
    ) {
        let (x, y) = building_world_center(t.position, t.block);
        let mut in_range = vec![];
        self.index.intersect(
            &self.entries,
            &Entry {
                x,
                y,
                size: SPEC.side,
                value: (t.position, t.block),
            },
            &mut in_range,
        );
        if c.efficiency > 0. {
            t.production_progress += work * c.optional;
            if t.production_progress >= SPEC.period {
                inventory_remove(&mut t.inventory, SPEC.item, SPEC.amount);
                t.production_progress = 0.;
            }
        }
        let amount = (1. + (SPEC.multiplier - 1.) * c.optional) * SPEC.percent * work;
        for i in in_range {
            let entry = self.entries[i];
            let (pos, block) = entry.value;
            if block_placement(block).privileged {
                continue;
            }
            let Some((hp, maximum)) = health(w, t.team, pos, block) else {
                continue;
            };
            if hp >= maximum - 0.001 {
                continue;
            }
            c.targets = true;
            if c.efficiency <= 0. {
                break;
            }
            if building_heal_suppressed(w, pos, block) {
                continue;
            }
            c.healed = true;
            let limit = block_health(block);
            let value = pending.entry(pos).or_default();
            if *value <= 0. {
                let size = entry.size / 8.;
                effect(w, f64::from(SPEC.chance * size * size), dt);
            }
            *value = value.max(amount * limit / 100.).min(limit - hp);
        }
    }
}

fn effect(w: &DynamicWorld, chance: f64, dt: f32) {
    let mut stream = w.game_state.extras.destruction.lock();
    if f64::from(stream.rand.next_float()) < chance * f64::from(dt) {
        stream.rand.next_float();
        stream.rand.next_float();
    }
}

fn health(w: &DynamicWorld, team: u8, pos: i32, block: i16) -> Option<(f32, f32)> {
    if is_core_block(block) {
        let cores = team_core_snapshot(w, team);
        if team == 1 && cores.first().map_or(w.core_position, |c| c.position) == pos {
            return Some((
                *w.game_state.core_health.read(),
                cores.first().map_or(w.core_max_health, |c| c.max_health),
            ));
        }
        return cores
            .iter()
            .find(|c| c.position == pos)
            .map(|c| (c.health, c.max_health));
    }
    if let Some(t) = w.tiles.get(&pos) {
        return (t.block == block && t.team == team)
            .then(|| (dynamic_tile_health(&t), block_health(block)));
    }
    w.base_buildings
        .get(&pos)
        .filter(|t| t.team == team && t.block == block)
        .map(|t| (t.health, block_health(block)))
}

fn commit(w: &DynamicWorld, out: &dyn FrameEmit, pending: &mut HashMap<i32, f32>) {
    let mut updates = Vec::new();
    for (pos, amount) in pending.drain() {
        // A late repair refers to a position, which may have changed owner
        // or be covered by a different building since the previous frame.
        let (origin, team, block) = if let Some(t) = dynamic_at(w, pos) {
            (t.position, t.team, t.block)
        } else if let Some(team) = core_team_at_position(w, pos) {
            (pos, team, 339)
        } else if pos == w.core_position && team_core_snapshot(w, 1).is_empty() {
            (pos, 1, 339)
        } else {
            let origin = base_origin(w, pos);
            let Some(b) = w.base_buildings.get(&origin) else {
                continue;
            };
            (origin, b.team, b.block)
        };
        let next = if is_core_block(block) {
            heal_core_at(w, team, origin, amount)
        } else {
            heal_direct(w, origin, team, amount)
        };
        if let Some(hp) = next {
            updates.push((origin, hp));
        }
    }
    if !updates.is_empty() {
        updates.sort_unstable_by_key(|u| u.0);
        if let Ok(frame) = encode_build_health_update_frame(&updates) {
            out.broadcast(frame);
        }
    }
}

pub(crate) fn advance(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    dt: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    let mut keys: Vec<_> = w
        .tiles
        .iter()
        .filter(|t| t.block == SPEC.block)
        .map(|t| (t.generation, t.position))
        .collect();
    if keys.is_empty() {
        return false;
    }
    keys.sort_unstable();
    let mut scans = HashMap::new();
    let mut committed = false;
    let mut pending = std::mem::take(&mut *w.game_state.extras.pending_regen.lock());
    for (generation, key) in keys {
        let Some(mut t) = w
            .tiles
            .get(&key)
            .filter(|t| t.generation == generation && t.block == SPEC.block)
            .map(|t| t.clone())
        else {
            continue;
        };
        let mut c = Cycle::get(&t);
        let cheat = w.wave_rules.read().team_rule(t.team).cheat;
        let work = c.consume(
            &mut t,
            power.get(&key).copied().unwrap_or_default(),
            dt,
            cheat,
        );
        let suppressed = building_heal_suppressed(w, key, t.block);
        if suppressed {
            effect(w, 0.03, dt);
        } else {
            scans
                .entry(t.team)
                .or_insert_with(|| Targets::new(w, t.team))
                .submit(w, &mut t, &mut c, work, dt, &mut pending);
        }
        c.store(&mut t);
        if let Some(mut live) = w
            .tiles
            .get_mut(&key)
            .filter(|a| a.generation == generation && a.block == SPEC.block)
        {
            *live = t;
        }
        if !suppressed && !committed {
            commit(w, out, &mut pending);
            committed = true;
        }
    }
    *w.game_state.extras.pending_regen.lock() = pending;
    true
}

#[cfg(test)]
mod tests;
