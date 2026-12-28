//! SectorInfo.prepare copies the whole shared module, including items
//! accepted above capacity by linked storage. Sector.addItems touches only
//! nonzero entries. SectorInfo.write clamps all entries when playing again.
use super::{Base, Stock, ITEMS};

pub(super) fn empty(items: &Stock) -> bool {
    items.iter().all(|&n| n == 0)
}

impl Base {
    pub(super) fn valid_stock(&self) -> bool {
        self.capacity >= 0
            && self.items.iter().zip(self.overflow).all(|(&n, extra)| {
                (0..=self.capacity).contains(&n)
                    && (extra == 0
                        || (self.has_core
                            && self.capacity > 0
                            && n == self.capacity
                            && extra > 0
                            && n.checked_add(extra).is_some()))
            })
    }

    pub fn amount(&self, index: usize) -> i32 {
        self.items[index] + self.overflow[index]
    }

    pub fn stock(&self) -> Stock {
        std::array::from_fn(|i| self.amount(i))
    }

    pub fn update_storage(&mut self, capacity: i32, items: &[i32]) {
        self.capacity = capacity.max(0);
        for i in 0..ITEMS {
            let amount = items.get(i).copied().unwrap_or(0).max(0);
            self.items[i] = amount.min(self.capacity);
            self.overflow[i] = if self.has_core && self.capacity > 0 {
                amount - self.items[i]
            } else {
                0
            };
        }
    }

    pub fn on_return(&self, capacity: i32) -> Stock {
        self.stock().map(|value| value.min(capacity.max(0)))
    }

    /// A zero entry in ItemSeq is skipped. Production entries instead come
    /// from a map and include zeroes after the first statistics refresh.
    pub(super) fn adjust(&mut self, index: usize, change: i32) {
        self.items[index] = self
            .amount(index)
            .saturating_add(change)
            .clamp(0, self.capacity);
        self.overflow[index] = 0;
    }

    pub fn pay_launch(&mut self, costs: &Stock, cargo: &Stock) -> bool {
        // Check both bills before changing any slot. The game then removes
        // the blueprint and starting cargo in two separate ItemSeq calls.
        if (0..ITEMS).any(|i| costs[i] < 0 || cargo[i] < 0 || self.amount(i) - costs[i] < cargo[i])
        {
            return false;
        }
        for batch in [costs, cargo] {
            for (i, &n) in batch.iter().enumerate() {
                if n > 0 {
                    self.adjust(i, -n);
                }
            }
        }
        true
    }
}
