//! Removing an actor moves the last member of each group into its slot.
//! A fire participates in both Groups.all and Groups.sync, a launch only
//! in the former and a player only in the latter. Neither order can be
//! inferred from the other or from entity IDs.
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Member {
    Unit(i32),
    Player(i32),
    Puddle(i32),
    Fire(i32),
    Weather(i32),
    Launch(i32),
}

impl Member {
    fn world(self) -> bool {
        !matches!(self, Self::Player(_) | Self::Unit(_))
    }

    fn sync(self) -> bool {
        !matches!(self, Self::Launch(_))
    }
}

#[derive(Debug, Default)]
struct Slots {
    actors: Vec<Member>,
    positions: HashMap<Member, usize>,
}

impl Slots {
    fn add(&mut self, actor: Member) {
        if let std::collections::hash_map::Entry::Vacant(entry) = self.positions.entry(actor) {
            entry.insert(self.actors.len());
            self.actors.push(actor);
        }
    }

    fn remove(&mut self, actor: Member) {
        if let Some(slot) = self.positions.remove(&actor) {
            self.actors.swap_remove(slot);
            if let Some(&moved) = self.actors.get(slot) {
                self.positions.insert(moved, slot);
            }
        }
    }

    // Keep any older unregistered members in restoration order. The
    // checkpoint only ranks members actually materialized in this world.
    fn restore(&mut self, saved: Vec<Member>) {
        let positions: HashMap<_, _> = saved.into_iter().enumerate().map(|(i, m)| (m, i)).collect();
        self.actors
            .sort_by_cached_key(|m| positions.get(m).copied().unwrap_or(usize::MAX));
        for (i, &actor) in self.actors.iter().enumerate() {
            self.positions.insert(actor, i);
        }
    }

    /// Detached records and imports without registration data retain
    /// the encoder's deterministic order after registered actors.
    fn order<T>(&self, values: &mut [T], key: impl Fn(&T) -> Member) {
        if values.len() > 1 && !self.actors.is_empty() {
            values
                .sort_by_cached_key(|v| self.positions.get(&key(v)).copied().unwrap_or(usize::MAX));
        }
    }
}

#[derive(Debug, Default)]
struct Groups {
    sync: Slots,
    all: Slots,
    cursor: usize,
    tiles: HashMap<Member, i32>,
}

/// Rev. 15 stores the two independent orders, never live socket identity.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct SavedGroups {
    /// Older checkpoints reconstruct the counter from visible IDs alone.
    #[serde(default)]
    pub next_id: i32,
    all: Vec<Member>,
    sync: Vec<Member>,
}

impl SavedGroups {
    pub fn valid(&self) -> bool {
        // A legacy save may omit one of the environmental sections. Only
        // rank entities found at startup, ignoring any such stale slots.
        const HAZARDS: usize = 2 * 65_536 + crate::game::weather::LIMIT;
        let valid = |slots: &[Member], belongs: fn(Member) -> bool| {
            let mut seen = HashSet::new();
            slots
                .iter()
                .all(|&m| belongs(m) && !matches!(m, Member::Player(_)) && seen.insert(m))
        };
        self.next_id >= 0
            && self.all.len() <= HAZARDS + crate::state::MAX_WORLD_ENTITIES
            && self.sync.len() <= HAZARDS + crate::state::MAX_WORLD_ENTITIES
            && valid(&self.all, Member::world)
            && valid(&self.sync, Member::sync)
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SyncGroup(Arc<Mutex<Groups>>);

impl SyncGroup {
    /// Numeric IDs, unlike group slots, share a namespace on the client.
    /// Check both groups so a live export can also be saved unambiguously.
    pub fn occupied(&self, id: i32) -> bool {
        use Member::*;
        let groups = self.0.lock();
        [Player(id), Unit(id)]
            .iter()
            .any(|m| groups.sync.positions.contains_key(m))
            || [Weather(id), Fire(id), Puddle(id), Launch(id)]
                .iter()
                .any(|m| groups.all.positions.contains_key(m))
    }

    pub fn allocate(&self, counter: &std::sync::atomic::AtomicI32) -> i32 {
        use std::sync::atomic::Ordering::Relaxed;
        loop {
            let id = counter.fetch_add(1, Relaxed);
            if !(0..i32::MAX - 2).contains(&id) || (1_000_000..3_000_000).contains(&id) {
                // Reserve the player bands even for a pending connection.
                let _ = counter.compare_exchange(id.wrapping_add(1), 3_000_000, Relaxed, Relaxed);
            } else if !self.occupied(id) {
                return id;
            }
        }
    }

    pub fn rekey_unit(&self, old: i32, new: i32) {
        let sync = &mut self.0.lock().sync;
        if let Some(i) = sync.positions.remove(&Member::Unit(old)) {
            sync.actors[i] = Member::Unit(new);
            sync.positions.insert(Member::Unit(new), i);
        }
    }

    pub fn add(&self, actor: Member) {
        self.append(actor, None);
    }

    pub fn add_at(&self, actor: Member, tile: i32) {
        debug_assert!(matches!(actor, Member::Fire(_) | Member::Puddle(_)));
        self.append(actor, Some(tile));
    }

    fn append(&self, actor: Member, tile: Option<i32>) {
        let mut groups = self.0.lock();
        if let Some(tile) = tile {
            groups.tiles.insert(actor, tile);
        }
        if actor.sync() {
            groups.sync.add(actor);
        }
        if actor.world() {
            groups.all.add(actor);
        }
    }

    pub fn remove(&self, actor: Member) {
        let mut groups = self.0.lock();
        if actor.sync() {
            groups.sync.remove(actor);
        }
        if actor.world() {
            if groups
                .all
                .positions
                .get(&actor)
                .is_some_and(|&index| index < groups.cursor)
            {
                groups.cursor -= 1;
            }
            groups.tiles.remove(&actor);
            groups.all.remove(actor);
        }
    }

    pub fn same_group(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// The game thread advances Groups.all before units. On removal,
    /// visit the actor swapped into the current slot. Newly appended
    /// members participate immediately. Never lock over an update.
    pub fn update_world(&self, mut visit: impl FnMut(Member, Option<i32>)) {
        self.0.lock().cursor = 0;
        loop {
            let (actor, tile) = {
                let mut g = self.0.lock();
                let Some(&member) = g.all.actors.get(g.cursor) else {
                    g.cursor = 0;
                    break;
                };
                g.cursor += 1;
                (member, g.tiles.get(&member).copied())
            };
            visit(actor, tile);
        }
    }

    pub fn order<T>(&self, values: &mut [T], key: impl Fn(&T) -> Member) {
        self.0.lock().sync.order(values, key);
    }

    pub fn checkpoint(&self, members: &HashSet<Member>, next_id: i32) -> SavedGroups {
        let group = self.0.lock();
        let saved = |slots: &Slots| {
            slots
                .actors
                .iter()
                .copied()
                .filter(|m| members.contains(m))
                .collect::<Vec<_>>()
        };
        let all = saved(&group.all);
        let sync = saved(&group.sync);
        SavedGroups { next_id, all, sync }
    }

    pub fn restore(&self, saved: SavedGroups) {
        let mut group = self.0.lock();
        group.all.restore(saved.all);
        group.sync.restore(saved.sync);
    }

    pub fn order_world<T>(&self, values: &mut [T], key: impl Fn(&T) -> Member) {
        self.0.lock().all.order(values, key);
    }
}

#[cfg(test)]
mod tests {
    use super::{HashSet, Member::*, SavedGroups, SyncGroup};

    #[test]
    fn world_turn_removal_and_creation_apply_before_the_next_callback() {
        let group = SyncGroup::default();
        group.add_at(Puddle(1), 41);
        group.add(Weather(2));
        group.add(Player(3));
        group.add(Launch(4));
        group.add_at(Fire(5), 42);
        let mut visited = Vec::new();
        group.update_world(|actor, tile| {
            visited.push((actor, tile));
            match actor {
                Puddle(1) => group.remove(actor),
                Fire(5) => group.add_at(Puddle(6), 43),
                Weather(2) => group.remove(Launch(4)),
                _ => {}
            }
        });
        assert_eq!(
            visited,
            [
                (Puddle(1), Some(41)),
                (Fire(5), Some(42)),
                (Weather(2), None),
                (Puddle(6), Some(43))
            ]
        );
        visited.clear();
        group.update_world(|actor, tile| visited.push((actor, tile)));
        assert_eq!(
            visited,
            [
                (Fire(5), Some(42)),
                (Weather(2), None),
                (Puddle(6), Some(43))
            ]
        );
    }

    #[test]
    fn checkpoint_only_orders_saved_units_and_cannot_add_a_controller_or_launch_to_sync() {
        let group = SyncGroup::default();
        for actor in [
            Player(1001),
            Unit(77),
            Weather(9),
            Launch(15),
            Fire(10),
            Unit(41),
        ] {
            group.add(actor);
        }
        group.remove(Weather(9));
        let saved = [Unit(41), Launch(15), Fire(10)].into_iter().collect();
        let mut order = group.checkpoint(&saved, 42);
        assert!(order.valid());
        assert_eq!(order.sync, [Unit(41), Fire(10)]);
        assert_eq!(order.all, [Fire(10), Launch(15)]);
        for actor in [Player(1001), Launch(15), Fire(10)] {
            order.sync.push(actor);
            assert!(!order.valid(), "{actor:?}");
            order.sync.pop();
        }
        let restarted = SyncGroup::default();
        restarted.add(Fire(10));
        restarted.restore(order.clone());
        assert_eq!(restarted.0.lock().sync.actors, [Fire(10)]);
        order.all[1] = Unit(41);
        assert!(!order.valid());
    }

    #[test]
    fn checkpoint_keeps_the_next_entity_id_even_with_empty_groups() {
        let group = SyncGroup::default();
        let saved = group.checkpoint(&HashSet::new(), 3_000_137);
        let mut json = serde_json::to_value(saved).unwrap();
        let read =
            |v: &serde_json::Value| serde_json::from_value::<SavedGroups>(v.clone()).unwrap();
        assert_eq!(read(&json).next_id, 3_000_137);
        json["next_id"] = serde_json::json!(-1);
        assert!(!read(&json).valid());
        json.as_object_mut().unwrap().remove("next_id");
        assert_eq!(read(&json).next_id, 0);
        assert!(read(&json).valid());
    }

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
        let groups = group.0.lock();
        let slots = &groups.sync;
        assert!(groups.all.actors.is_empty());
        assert!(slots.positions.is_empty() && slots.actors.is_empty());
    }
}
