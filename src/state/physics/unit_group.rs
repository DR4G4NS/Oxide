//! Groups.unit uses one cursor for the duration of update(). New members
//! are eligible immediately. Removing an earlier member can give a second
//! turn to the current unit and move a later member behind the cursor.
use std::collections::HashMap;

#[derive(Debug, Default)]
pub(crate) struct UnitGroup {
    ids: Vec<i32>,
    slots: HashMap<i32, usize>,
    next: usize,
}

impl UnitGroup {
    pub fn add(&mut self, id: i32) -> bool {
        use std::collections::hash_map::Entry;
        let Entry::Vacant(entry) = self.slots.entry(id) else {
            return false;
        };
        entry.insert(self.ids.len());
        self.ids.push(id);
        true
    }

    /// A passenger can still be in Groups.unit when dropped. A new ID
    /// then replaces its existing slot without a second turn.
    pub fn rekey(&mut self, old: i32, new: i32) {
        if let Some(index) = self.slots.remove(&old) {
            self.ids[index] = new;
            self.slots.insert(new, index);
        }
    }

    pub fn remove(&mut self, id: i32) -> bool {
        let Some(index) = self.slots.remove(&id) else {
            return false;
        };
        self.ids.swap_remove(index);
        if let Some(moved) = self.ids.get(index) {
            self.slots.insert(*moved, index);
        }
        if index < self.next {
            self.next -= 1;
        }
        true
    }

    pub fn slot(&self, id: i32) -> Option<usize> {
        self.slots.get(&id).copied()
    }

    pub fn contains(&self, id: &i32) -> bool {
        self.slots.contains_key(id)
    }

    pub fn iter(&self) -> std::slice::Iter<'_, i32> {
        self.ids.iter()
    }

    pub fn snapshot(&self) -> Vec<i32> {
        self.ids.clone()
    }

    pub fn begin(&mut self) {
        self.next = 0;
    }

    /// The lock is released before processing each ID. A controller
    /// can then add or remove bodies, including the one just returned.
    pub fn next_turn(&mut self) -> Option<i32> {
        let id = *self.ids.get(self.next)?;
        self.next += 1;
        Some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appending_and_removing_before_during_and_after_the_current_turn() {
        for removed in 1..=4 {
            let mut g = UnitGroup::default();
            for i in 1..=4 {
                assert!(g.add(i));
            }
            assert!(!g.add(4));
            g.begin();
            assert_eq!(g.next_turn(), Some(1));
            assert_eq!(g.next_turn(), Some(2));
            assert!(g.remove(removed));
            assert!(!g.remove(removed));
            assert!(g.add(5));
            let rest: Vec<_> = std::iter::from_fn(|| g.next_turn()).collect();
            let expected: &[i32] = match removed {
                1 => &[2, 3, 5],
                2 => &[4, 3, 5],
                3 => &[4, 5],
                _ => &[3, 5],
            };
            assert_eq!(rest, expected);
            assert_eq!(g.slot(removed), None);
            for (i, &id) in g.iter().enumerate() {
                assert_eq!(g.slot(id), Some(i));
            }
            g.begin();
            assert_eq!(
                std::iter::from_fn(|| g.next_turn()).collect::<Vec<_>>(),
                g.snapshot()
            );
            for id in g.snapshot() {
                assert!(g.remove(id));
            }
            assert!(g.snapshot().is_empty());
        }
    }
}
