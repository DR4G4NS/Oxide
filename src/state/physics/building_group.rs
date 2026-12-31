//! The next building pass begins at slot zero. Removals and reactivation
//! change the slot order even when the set of live tiles stays the same.
use super::BuildingGroup;
use std::collections::HashMap;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct BuildingOrder {
    pub active: Vec<(i32, u64)>,
    pub sleeping: Vec<(i32, u64)>,
    pub idle: Vec<(i32, f32)>,
}

impl BuildingGroup {
    /// Reconcile a private copy. Saving a map must never move the live
    /// update cursor or wake a receiver between two building passes.
    pub(crate) fn checkpoint(mut self, live: &HashMap<i32, (u64, i16)>) -> Option<BuildingOrder> {
        if !self.initialized || live.is_empty() {
            return None;
        }
        self.reconcile(live);
        if !self.has_idle()
            && self
                .entries
                .is_sorted_by_key(|&(p, g)| (g, p & 0xffff, p >> 16))
        {
            // Native registration already reconstructs this exact order.
            return None;
        }
        let mut sleeping: Vec<_> = self.sleeping.into_iter().collect();
        let mut idle: Vec<_> = self.idle.into_iter().collect();
        sleeping.sort_unstable();
        idle.sort_unstable_by_key(|e| e.0);
        Some(BuildingOrder {
            active: self.entries,
            sleeping,
            idle,
        })
    }
}

impl BuildingOrder {
    pub(crate) fn restore(&self) -> BuildingGroup {
        BuildingGroup {
            entries: self.active.clone(),
            slots: self
                .active
                .iter()
                .enumerate()
                .map(|(i, &(pos, _))| (pos, i))
                .collect(),
            initialized: true,
            sleeping: self.sleeping.iter().copied().collect(),
            idle: self.idle.iter().copied().collect(),
            cursor: 0,
        }
    }
}
