//! Positions awaiting the next BuildHealthUpdate for one world. A hit,
//! repair or replacement before the poll must not enqueue a second pair.
//! The network message uses the building present at delivery time.
use parking_lot::Mutex;

#[derive(Debug, Default)]
pub(crate) struct HealthChanges(Mutex<Positions>);

#[derive(Debug, Default)]
struct Positions {
    slots: Vec<i32>,
    zero: bool,
    count: usize,
}

impl Positions {
    // Match the observable iteration order of a default Arc IntSet.
    // Position zero has a dedicated slot before the rest of the table.
    fn place(slots: &mut [i32], pos: i32) -> bool {
        let hash = (pos as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mask = slots.len() - 1;
        let mut index = (hash >> (64 - slots.len().trailing_zeros())) as usize;
        loop {
            match slots[index] {
                0 => {
                    slots[index] = pos;
                    return true;
                }
                found if found == pos => return false,
                _ => index = (index + 1) & mask,
            }
        }
    }

    fn mark(&mut self, pos: i32) {
        if pos == 0 {
            self.count += usize::from(!self.zero);
            self.zero = true;
            return;
        }
        if self.slots.is_empty() {
            self.slots.resize(64, 0);
        }
        if !Self::place(&mut self.slots, pos) {
            return;
        }
        self.count += 1;
        if self.count >= self.slots.len() * 4 / 5 {
            let mut next = vec![0; self.slots.len() * 2];
            for &old in self.slots.iter().filter(|&&key| key != 0) {
                Self::place(&mut next, old);
            }
            self.slots = next;
        }
    }
}

impl HealthChanges {
    pub fn mark_building(&self, pos: i32) {
        self.0.lock().mark(pos);
    }

    pub fn has_changes(&self) -> bool {
        self.0.lock().count != 0
    }

    /// Release the queue lock before looking at any tile. Clear keeps
    /// the allocation, which also preserves the table size for next time.
    pub fn take_positions(&self) -> Vec<i32> {
        let mut queued = self.0.lock();
        let mut positions = Vec::with_capacity(queued.count);
        if std::mem::take(&mut queued.zero) {
            positions.push(0);
        }
        for slot in &mut queued.slots {
            if *slot != 0 {
                positions.push(std::mem::take(slot));
            }
        }
        queued.count = 0;
        positions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_and_negative_positions_are_distinct_across_resizes_and_reuse() {
        let changes = HealthChanges::default();
        for _ in 0..3 {
            for pos in -150..=150 {
                changes.mark_building(pos);
                changes.mark_building(pos);
            }
            let mut batch = changes.take_positions();
            assert_eq!(batch[0], 0);
            batch.sort_unstable();
            assert_eq!(batch, (-150..=150).collect::<Vec<_>>());
            assert!(!changes.has_changes());
        }
    }
}
