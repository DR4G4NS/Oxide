//! Independent order of Groups.sync. Removing a unit moves the last
//! synchronized actor into its slot, which can be a player or a fire.
//! Neither the unit list nor entity IDs encode that order.
use parking_lot::Mutex;
use std::{collections::HashMap, sync::Arc};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Member {
    Unit(i32),
    Player(i32),
    Puddle(i32),
    Fire(i32),
    Weather(i32),
}

#[derive(Debug, Default)]
struct Slots {
    actors: Vec<Member>,
    positions: HashMap<Member, usize>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SyncGroup(Arc<Mutex<Slots>>);

impl SyncGroup {
    pub fn add(&self, actor: Member) {
        let mut group = self.0.lock();
        let slot = group.actors.len();
        if let std::collections::hash_map::Entry::Vacant(entry) = group.positions.entry(actor) {
            entry.insert(slot);
            group.actors.push(actor);
        }
    }

    pub fn remove(&self, actor: Member) {
        let mut group = self.0.lock();
        if let Some(slot) = group.positions.remove(&actor) {
            group.actors.swap_remove(slot);
            if let Some(&moved) = group.actors.get(slot) {
                group.positions.insert(moved, slot);
            }
        }
    }

    /// Detached records and imported worlds without order metadata retain
    /// the encoder's deterministic order after registered actors.
    pub fn order<T>(&self, values: &mut [T], key: impl Fn(&T) -> Member) {
        if values.len() < 2 {
            return;
        }
        let group = self.0.lock();
        if !group.actors.is_empty() {
            values.sort_by_cached_key(|v| {
                group.positions.get(&key(v)).copied().unwrap_or(usize::MAX)
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Member::*, SyncGroup};

    #[test]
    fn removal_swaps_across_kinds_and_reentry_appends_without_duplicates() {
        let group = SyncGroup::default();
        for actor in [Player(5), Unit(1), Player(2), Unit(3), Fire(7)] {
            group.add(actor);
            group.add(actor);
        }
        group.remove(Unit(1));
        group.remove(Unit(1));
        group.remove(Player(5));
        group.add(Unit(1));
        let mut members = [
            Weather(17),
            Player(2),
            Unit(1),
            Fire(7),
            Unit(3),
            Puddle(10),
        ];
        group.order(&mut members, |&v| v);
        assert_eq!(
            members,
            [
                Unit(3),
                Fire(7),
                Player(2),
                Unit(1),
                Weather(17),
                Puddle(10)
            ]
        );
        for actor in members {
            group.remove(actor);
        }
        let slots = group.0.lock();
        assert!(slots.positions.is_empty() && slots.actors.is_empty());
    }
}
