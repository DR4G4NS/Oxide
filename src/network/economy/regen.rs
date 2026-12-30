//! Regeneration uses the previous scan to gate consumers. The first tower
//! that runs without suppression commits all pending repairs. Later towers
//! submit to the same table for the next frame, with one maximum per cell.
use super::{building_heal_suppressed, inventory_count, inventory_remove, stored_liquid_amount};
use crate::{
    game::{
        building::REGEN as SPEC,
        content::{block_health, block_placement},
    },
    network::{
        buildings::{
            base::set_liquid,
            construction::{base_origin, building_world_center, dynamic_at},
            data::BuildingData,
            snapshot::{dynamic_tile_health, is_core_block},
        },
        combat::heal_core_at,
        units::{
            mining::heal_direct,
            nearby::{Entry, Index},
        },
        world::{core_team_at_position, team_core_snapshot, DynamicTile, DynamicWorld},
    },
};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::atomic::Ordering};

pub(crate) const REGEN_PROJECTOR_BLOCK: i16 = SPEC.block;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct Cycle {
    /// The reference list changes on a world edit, even if the unit has
    /// crossed the edge of this square since its last scan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scan: Option<(f32, f32)>,
    #[serde(skip)]
    revision: Option<u64>,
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
            && self
                .scan
                .is_none_or(|(x, y)| x.is_finite() && y.is_finite())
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
/// Use the team's live building tree. Detached worlds without a published
/// tree construct their local index lazily and keep it until the next edit.
#[derive(Default)]
struct Targets {
    detached: Option<(Vec<Building>, Index)>,
}

impl Targets {
    fn within(&mut self, w: &DynamicWorld, team: u8, at: (f32, f32)) -> Vec<(i32, i16)> {
        let (x, y) = at;
        if let Some(sites) = w.strategy.target_sites.read().as_ref() {
            let mut found = Vec::new();
            let side = SPEC.side;
            sites.visit_rect(
                [x - side / 2., y - side / 2., side, side],
                |other| other == team,
                |pos| {
                    if let Some(block) = sites.block(pos) {
                        found.push((pos, block));
                    }
                },
            );
            return found;
        }
        let (entries, index) = self.detached.get_or_insert_with(|| {
            let entries = crate::network::units::nearby::building_entries(w, team);
            let index = Index::buildings(w, &entries);
            (entries, index)
        });
        let mut found = Vec::new();
        index.visit_rect(
            entries,
            [x - SPEC.side / 2., y - SPEC.side / 2., SPEC.side, SPEC.side],
            &mut |site| found.push(site.value),
        );
        found
    }

    fn submit(
        &mut self,
        w: &DynamicWorld,
        t: &mut DynamicTile,
        c: &mut Cycle,
        work: f32,
        dt: f32,
        pending: &mut HashMap<i32, f32>,
    ) {
        let (x, y) = c
            .scan
            .unwrap_or_else(|| building_world_center(t.position, t.block));
        let in_range = self.within(w, t.team, (x, y));
        if c.efficiency > 0. {
            t.production_progress += work * c.optional;
            if t.production_progress >= SPEC.period {
                inventory_remove(&mut t.inventory, SPEC.item, SPEC.amount);
                t.production_progress = 0.;
            }
        }
        let amount = (1. + (SPEC.multiplier - 1.) * c.optional) * SPEC.percent * work;
        for (pos, block) in in_range {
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
                let size = f32::from(crate::game::content::block_size(block));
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

fn commit(w: &DynamicWorld, pending: &mut HashMap<i32, f32>) {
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
        if is_core_block(block) {
            heal_core_at(w, team, origin, amount);
        } else {
            heal_direct(w, origin, team, amount);
        }
    }
}

pub(crate) fn begin(w: &DynamicWorld) {
    w.strategy.carried_regen.store(false, Ordering::Relaxed);
}

/// A carried projector runs in the unit group before the building pass.
/// Later sources in either group merge into the next frame's pending map.
pub(crate) fn in_flight(
    w: &DynamicWorld,
    t: &mut DynamicTile,
    dt: f32,
    at: (f32, f32),
) -> (f32, f32, bool) {
    let revision = w.navigation_revision.load(Ordering::Relaxed);
    let mut c = Cycle::get(t);
    if c.scan.is_none() || c.revision.is_some_and(|old| old != revision) {
        c.scan = Some(at);
    }
    c.revision = Some(revision);
    let cheat = w.wave_rules.read().team_rule(t.team).cheat;
    let work = c.consume(t, t.power_stored, dt, cheat);
    let queue = &w.game_state.extras.pending_regen;
    let mut pending = std::mem::take(&mut *queue.lock());
    Targets::default().submit(w, t, &mut c, work, dt, &mut pending);
    c.store(t);
    if !w.strategy.carried_regen.swap(true, Ordering::Relaxed) {
        commit(w, &mut pending);
    }
    *queue.lock() = pending;
    (c.efficiency, c.optional, c.supplied)
}

/// The first unsuppressed projector in the group commits pending
/// repairs. Rebuild the target index after map edits without resetting
/// the shared commit flag or dropping later submissions.
#[derive(Default)]
pub(crate) struct Turns {
    scans: HashMap<u8, Targets>,
    revision: u64,
    pending: Option<HashMap<i32, f32>>,
    committed: bool,
}

impl Turns {
    pub(crate) fn update(&mut self, w: &DynamicWorld, mut t: DynamicTile, dt: f32, power: f32) {
        let (key, generation) = (t.position, t.generation);
        let revision = w
            .navigation_revision
            .load(std::sync::atomic::Ordering::Relaxed);
        if revision != self.revision {
            self.scans.clear();
            self.revision = revision;
        }
        let pending = self
            .pending
            .get_or_insert_with(|| std::mem::take(&mut *w.game_state.extras.pending_regen.lock()));
        let mut c = Cycle::get(&t);
        c.scan = None;
        c.revision = None;
        let cheat = w.wave_rules.read().team_rule(t.team).cheat;
        let work = c.consume(&mut t, power, dt, cheat);
        t.modifiers.power_ready = Some(c.supplied);
        let suppressed = building_heal_suppressed(w, key, t.block);
        if suppressed {
            effect(w, 0.03, dt);
        } else {
            self.scans
                .entry(t.team)
                .or_default()
                .submit(w, &mut t, &mut c, work, dt, pending);
        }
        c.store(&mut t);
        if let Some(mut live) = w
            .tiles
            .get_mut(&key)
            .filter(|a| a.generation == generation && a.block == SPEC.block)
        {
            *live = t;
        }
        if !suppressed && !self.committed && !w.strategy.carried_regen.load(Ordering::Relaxed) {
            commit(w, pending);
            self.committed = true;
        }
    }
    pub(crate) fn finish(self, w: &DynamicWorld) {
        if let Some(pending) = self.pending {
            *w.game_state.extras.pending_regen.lock() = pending;
        }
    }
}

#[cfg(test)]
pub(crate) fn advance(w: &DynamicWorld, dt: f32, power: &HashMap<i32, f32>) -> bool {
    let mut keys: Vec<_> = w
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter(|t| t.block == SPEC.block)
        .map(|t| (t.generation, t.position))
        .collect();
    if keys.is_empty() {
        return false;
    }
    keys.sort_unstable();
    let mut turns = Turns::default();
    for (generation, key) in keys {
        let Some(t) = w
            .tiles
            .get(&key)
            .filter(|t| t.generation == generation && t.block == SPEC.block)
            .map(|t| t.clone())
        else {
            continue;
        };
        turns.update(w, t, dt, power.get(&key).copied().unwrap_or_default());
    }
    turns.finish(w);
    true
}

#[cfg(test)]
mod tests;
