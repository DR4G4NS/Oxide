//! Late repairs follow a cell, even after a change of owner. Suppression
//! remains active at exactly zero and expires on the next positive delta.
//! Both tables are transient on a native load.
use super::DynamicWorld;
use crate::game::{
    abilities::{field, SUPPRESSION},
    content::{block_health, BLOCK_COUNT},
    unit_types::UNIT_COUNT,
};
use std::collections::HashSet;

type Cells = Vec<(i32, f32)>;

#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize)]
pub(super) struct Healing {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    repairs: Cells,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    suppression: Cells,
}

impl Healing {
    pub(super) fn empty(&self) -> bool {
        self.repairs.is_empty() && self.suppression.is_empty()
    }

    pub(super) fn capture(w: &DynamicWorld) -> Self {
        let mut repairs: Cells = w
            .game_state
            .extras
            .pending_regen
            .lock()
            .iter()
            .map(|(&p, &v)| (p, v))
            .collect();
        let mut suppression: Cells = w.heal_suppression.iter().map(|v| (*v.key(), *v)).collect();
        repairs.sort_unstable_by_key(|e| e.0);
        suppression.sort_unstable_by_key(|e| e.0);
        Self {
            repairs,
            suppression,
        }
    }

    pub(super) fn valid(&self, within: impl Fn(i32) -> bool) -> bool {
        let cells = |entries: &Cells, limit: f32| {
            let mut used = HashSet::new();
            entries.iter().all(|&(pos, value)| {
                within(pos) && used.insert(pos) && (0.0..=limit).contains(&value)
            })
        };
        // A replacement can have less health than the queued amount. The
        // bound comes from the original block catalog, not today's tile.
        (self.repairs.is_empty()
            || cells(
                &self.repairs,
                (0..BLOCK_COUNT as i16).map(block_health).fold(0., f32::max),
            ))
            && (self.suppression.is_empty()
                || cells(
                    &self.suppression,
                    (0..UNIT_COUNT as i16)
                        .filter_map(|u| field(u, SUPPRESSION))
                        .map(|s| s.reload + 1.)
                        .fold(0., f32::max),
                ))
    }

    pub(super) fn install(self, world: &DynamicWorld) {
        *world.game_state.extras.pending_regen.lock() = self.repairs.into_iter().collect();
        world.heal_suppression.clear();
        for (pos, value) in self.suppression {
            world.heal_suppression.insert(pos, value);
        }
    }
}
