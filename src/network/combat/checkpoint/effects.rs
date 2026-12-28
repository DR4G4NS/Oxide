//! Keep the original insertion order of tasks waiting for the next
//! simulation clock update. Retiring a unit is conditional on its team
//! at execution time. A building task follows the original instance.
use super::{point, DynamicTile, DynamicWorld, EnemyUnit};
use crate::{
    game::{content::liquid_stats, reactor::reactor},
    network::buildings::snapshot::is_core_block,
    state::destruction::{CoreLoss, DeathEffect, Destruction, TimedEffect},
};
use dashmap::DashMap;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

type Position = (i32, (f32, f32));

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(super) struct Effects {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pending: Vec<TimedEffect>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    cores: Vec<CoreLoss>,
    #[serde(default)]
    last: [Vec<Position>; 2],
}

fn original(tiles: &DashMap<i32, DynamicTile>, position: i32, generation: u64) -> bool {
    tiles.get(&position).map_or(generation == 0, |b| {
        b.generation == generation && b.block != 0
    })
}

impl Effects {
    pub(super) fn empty(&self) -> bool {
        self.pending.is_empty() && self.cores.is_empty() && self.last.iter().all(Vec::is_empty)
    }

    pub(super) fn capture(w: &DynamicWorld) -> Self {
        let queue = w.game_state.extras.destruction.lock();
        let mut pending = queue.effects.clone();
        let cores = queue.lost_cores.clone();
        let mut last = std::array::from_fn(|i| {
            queue.final_positions[i]
                .iter()
                .map(|(&id, &xy)| (id, xy))
                .collect::<Vec<_>>()
        });
        drop(queue);
        for entries in &mut last {
            entries.sort_unstable_by_key(|e| e.0);
        }
        // Discard references to expired sessions, removed units and
        // superseded buildings before the IDs can be assigned again.
        pending.retain(|event| match event.action {
            DeathEffect::RetireUnit { id, .. } => w.enemies.contains_key(&id),
            DeathEffect::RetireBuilding {
                position,
                generation,
            } => original(&w.tiles, position, generation),
            _ => true,
        });
        Self {
            pending,
            cores,
            last,
        }
    }

    pub(super) fn valid(
        &self,
        bodies: &[EnemyUnit],
        tiles: &DashMap<i32, DynamicTile>,
        within: impl Fn(i32) -> bool,
    ) -> bool {
        if self.empty() {
            return true;
        }
        let units: HashSet<_> = bodies.iter().map(|u| u.id).collect();
        self.last.iter().all(|entries| {
            entries.is_sorted_by(|a, b| a.0 < b.0)
                && entries.iter().all(|&(_, position)| point(position))
        }) && self
            .cores
            .iter()
            .all(|loss| loss.team != 0 && is_core_block(loss.block) && within(loss.position))
            && self.pending.iter().all(|event| {
                let delay = event.delay;
                // A packing operation must never wrap an outlying origin
                // into an unrelated tile. Allow the usual out-of-map margin.
                let coordinate = |n: f32| {
                    n.is_finite() && i16::try_from(crate::network::combat::world_to_tile(n)).is_ok()
                };
                if !coordinate(event.x) || !coordinate(event.y) || !delay.is_finite() || delay < 0.
                {
                    return false;
                }
                match event.action {
                    DeathEffect::RetireUnit { id, .. } => delay <= 300. && units.contains(&id),
                    DeathEffect::RetireBuilding {
                        position,
                        generation,
                    } => delay <= 360. && within(position) && original(tiles, position, generation),
                    DeathEffect::Reactor(block) => delay == 0. && reactor(block).is_some(),
                    DeathEffect::Ignite(pos) => within(pos),
                    DeathEffect::TileDamage { damage, radius, .. } => {
                        delay == 0. && point((damage, radius)) && damage > 0. && radius > 0.
                    }
                    DeathEffect::Wave { damage, radius, .. } => {
                        delay <= 48.
                            && damage.is_finite()
                            && damage > 1.
                            && radius > 0.
                            && radius <= 50.
                    }
                    DeathEffect::Bolt { damage, length } => {
                        delay <= 9.6
                            && damage.is_finite()
                            && damage >= 3.
                            && (6..=23).contains(&length)
                    }
                    DeathEffect::Fireball => delay <= 14.5,
                    DeathEffect::Spill {
                        liquid,
                        amount,
                        radius,
                    } => {
                        liquid_stats(liquid).is_some()
                            && delay <= 14.5
                            && amount > 0.
                            && amount <= 10.
                            && (0..=4 * i32::from(u8::MAX)).contains(&radius)
                            && radius % 4 == 0
                    }
                }
            })
    }

    pub(super) fn restore(self, queue: &mut Destruction) {
        queue.effects = self.pending;
        queue.lost_cores = self.cores;
        queue.final_positions = self.last.map(|entries| entries.into_iter().collect());
    }
}
