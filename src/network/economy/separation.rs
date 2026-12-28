//! Each separator has a private integer counter seeded by its packed position.
//! The next material must stay stable across saves, load order and checkpoints.
use super::{
    accept_logistics_item_from, inventory_add, inventory_count, inventory_remove, inventory_total,
    stored_liquid_amount, support::lerp_delta,
};
use crate::{
    engine::arc_rand::ArcRand,
    game::{content::block_stats, production::recipe},
    network::{
        buildings::{base::set_liquid, data::BuildingData, router::neighbors},
        world::{DynamicTile, DynamicWorld},
    },
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    io::{Error, ErrorKind, Result},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Separator {
    pub progress: f32,
    pub warmup: f32,
    pub efficiency: f32,
    pub seed: i32,
    clock: f32,
    cursor: usize,
}
fn draw(seed: i32, width: u32) -> i32 {
    let mut rand = ArcRand::new(i64::from(seed));
    // Mathf.randomSeed(start,end) advances once for power-of-two upper endpoints.
    if (width - 1).is_power_of_two() {
        rand.next_long();
    }
    rand.below(width) as i32
}
impl Separator {
    pub(crate) fn from_tile(t: &DynamicTile) -> Self {
        if let Some(BuildingData::Separator(state)) = t.building_data.as_deref() {
            return *state;
        }
        let time = recipe(t.block).expect("separator").separation;
        Self {
            progress: (t.production_progress / time).clamp(0., 1.),
            // Older JSON saves kept the completed draw count in the
            // transport clock. Carry it forward from the native tile seed.
            seed: draw(t.position, i32::MAX as u32)
                .wrapping_add(t.transport_progress.max(0.) as i32),
            ..Default::default()
        }
    }
    pub(crate) fn valid(&self, block: i16) -> bool {
        matches!(block, 193 | 194)
            && (0. ..=1.).contains(&self.warmup)
            && (0. ..=1.).contains(&self.progress)
            && (0. ..=1.).contains(&self.efficiency)
            && self.clock.is_finite()
            && self.clock >= 0.
            && self.cursor <= 64
    }
    fn store(self, t: &mut DynamicTile) {
        t.production_progress = self.progress * recipe(t.block).expect("separator").separation;
        t.building_data = Some(Box::new(BuildingData::Separator(self)));
    }
    fn choose(&mut self, items: &[(i16, i32)]) -> i16 {
        let total = items.iter().map(|q| q.1).sum::<i32>();
        let mut pick = draw(self.seed, total as u32);
        self.seed = self.seed.wrapping_add(1);
        for &(id, n) in items {
            if pick < n {
                return id;
            }
            pick -= n;
        }
        unreachable!("initialized weighted result")
    }
    fn offer(
        &mut self,
        w: &DynamicWorld,
        t: &DynamicTile,
        adj: &[(i32, i16)],
        selected: Option<i16>,
    ) -> Option<i16> {
        let mask = block_stats(t.block).item_filter;
        for _ in 0..adj.len() {
            let next = adj[self.cursor % adj.len()].0;
            self.cursor = (self.cursor + 1) % adj.len();
            if let Some(id) = selected {
                if accept_logistics_item_from(w, next, id, Some(t.position), 0) {
                    return Some(id);
                }
            } else {
                for id in 0..22 {
                    if mask & (1 << id) == 0
                        && inventory_count(&t.inventory, id) > 0
                        && accept_logistics_item_from(w, next, id, Some(t.position), 0)
                    {
                        return Some(id);
                    }
                }
            }
        }
        None
    }
}

/// A carried separator keeps its progress. Building.created runs again
/// after the payload acquires its destination tile.
pub(crate) fn placed(t: &mut DynamicTile) {
    let mut s = Separator::from_tile(t);
    s.seed = draw(t.position, i32::MAX as u32);
    s.store(t);
}

pub(crate) fn read_tail(t: &mut DynamicTile, raw: &[u8], revision: u8) -> Result<()> {
    if raw.len() < if revision == 1 { 12 } else { 8 } {
        return Err(Error::new(ErrorKind::UnexpectedEof, "short separator"));
    }
    let mut state = Separator {
        progress: f32::from_be_bytes(raw[..4].try_into().unwrap()),
        warmup: f32::from_be_bytes(raw[4..8].try_into().unwrap()),
        seed: draw(t.position, i32::MAX as u32),
        ..Default::default()
    };
    if revision == 1 {
        state.seed = i32::from_be_bytes(raw[8..12].try_into().unwrap());
    }
    // Old Oxide map chunks wrote an elapsed counter and a zero seed.
    // A native fractional tail must be preserved verbatim, including seed 0.
    if state.progress > 1. && revision == 1 && state.seed == 0 {
        state.progress /= recipe(t.block).expect("separator").separation;
    }
    if !state.valid(t.block) {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "invalid separator progress",
        ));
    }
    state.store(t);
    Ok(())
}

pub(super) fn requests_power(w: &DynamicWorld, t: &DynamicTile) -> bool {
    let r = recipe(t.block).expect("separator recipe");
    let reserved: i32 = r
        .items
        .iter()
        .map(|&(item, _)| inventory_count(&t.inventory, item))
        .sum();
    t.enabled
        && inventory_total(&t.inventory) - reserved < block_stats(t.block).item_capacity
        && (w.wave_rules.read().team_rule(t.team).cheat
            || r.items
                .iter()
                .all(|&(id, n)| inventory_count(&t.inventory, id) >= n)
                && r.liquids
                    .iter()
                    .all(|&(id, _)| stored_liquid_amount(t, id) > 0.))
}

fn step(w: &DynamicWorld, mut t: DynamicTile, delta: f32, power: f32) -> bool {
    let r = recipe(t.block).expect("separator recipe");
    let mut state = Separator::from_tile(&t);
    let before = state;
    let dt = delta * t.modifiers.time_scale;
    let cheat = w.wave_rules.read().team_rule(t.team).cheat;
    let (liquid, rate) = r.liquids[0];
    let available = stored_liquid_amount(&t, liquid);
    let eff = if !requests_power(w, &t) {
        0.
    } else if cheat {
        1.
    } else if dt > 0.00000001 {
        power.clamp(0., 1.).min(available / (rate * dt))
    } else {
        0.
    };
    let effective = dt * eff;
    if eff > 0. && !cheat {
        set_liquid(&mut t, liquid, (available - rate * effective).max(0.));
    }
    state.efficiency = eff;
    state.clock += delta;
    state.warmup = lerp_delta(state.warmup, f32::from(eff > 0.), 0.02, delta);
    state.progress += 1. / r.separation * effective;
    let craft = state.progress >= 1.;
    let dump = state.clock >= r.dump_time / t.modifiers.time_scale;
    let adj = if craft || dump && !t.inventory.is_empty() {
        neighbors(w, &t)
    } else {
        vec![]
    };
    if craft {
        state.progress %= 1.;
        let selected = state.choose(&r.products);
        for &(id, n) in &r.items {
            inventory_remove(&mut t.inventory, id, n);
        }
        if inventory_count(&t.inventory, selected) < block_stats(t.block).item_capacity {
            // Record one output for offload, whether it stays here or goes
            // straight to a neighbour. A later dump is just a transfer.
            crate::network::simulation::campaign::produced(w, t.team, 0, selected, 1);
            if state.offer(w, &t, &adj, Some(selected)).is_none() {
                inventory_add(&mut t.inventory, selected, 1);
            }
        }
    }
    let mut sent = false;
    if dump {
        state.clock = 0.;
        if let Some(id) = state.offer(w, &t, &adj, None) {
            sent = inventory_remove(&mut t.inventory, id, 1);
        }
    }
    let Some(mut live) = w
        .tiles
        .get_mut(&t.position)
        .filter(|b| b.identity() == t.identity())
    else {
        return false;
    };
    live.liquid_inventory = t.liquid_inventory;
    live.stored_liquid = t.stored_liquid;
    live.liquid_amount = t.liquid_amount;
    live.inventory = t.inventory;
    live.power_stored = power.clamp(0., 1.);
    state.store(&mut live);
    sent || craft || before.warmup != state.warmup || eff > 0. || before.efficiency != eff
}

pub(super) fn run(w: &DynamicWorld, delta: f32, power: &HashMap<i32, f32>) -> bool {
    let mut keys: Vec<_> = w
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter(|t| matches!(t.block, 193 | 194))
        .map(|t| (t.generation, t.position))
        .collect();
    keys.sort_unstable();
    let mut changed = false;
    for (generation, key) in keys {
        let Some(t) = w
            .tiles
            .get(&key)
            .filter(|t| generation == t.generation && matches!(t.block, 193 | 194))
            .map(|t| t.clone())
        else {
            continue;
        };
        changed |= step(w, t, delta, power.get(&key).copied().unwrap_or(0.));
    }
    changed
}
