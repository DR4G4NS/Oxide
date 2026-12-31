//! ResearchDialog keeps one entry for *every* available sector, even
//! those with none of the requested item. Rounding can exhaust a payment
//! partway through this table, so collisions and resizes affect balances.
use super::{playable, Base, Campaign};

struct Donor<'a> {
    sector: u16,
    hash: i32,
    current: bool,
    base: &'a mut Base,
}

pub(super) struct Funding<'a>(Vec<Donor<'a>>);

fn place<'a>(slots: &mut [Option<Donor<'a>>], donor: Donor<'a>) {
    let bits = (donor.hash as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let mut slot = (bits >> (64 - slots.len().trailing_zeros())) as usize;
    while slots[slot].is_some() {
        slot = (slot + 1) & (slots.len() - 1);
    }
    slots[slot] = Some(donor);
}

impl<'a> Funding<'a> {
    pub(super) fn new(
        campaign: &'a mut Campaign,
        planet: &str,
        active: &str,
        identity: impl Fn(u16) -> i32,
    ) -> Self {
        let mut donors: Vec<_> = campaign
            .bases
            .iter_mut()
            .filter_map(|(key, base)| {
                let (name, sector) = playable(key)?;
                let current = key == active;
                (planet == name && base.available(current)).then(|| Donor {
                    sector,
                    hash: identity(sector),
                    current,
                    base,
                })
            })
            .collect();
        // Planet.sectors inserts in numeric order. Arc ObjectMap grows at
        // 80% occupancy and reinserts in the old table's iteration order.
        donors.sort_unstable_by_key(|donor| donor.sector);
        let mut slots = Vec::new();
        slots.resize_with(64, || None);
        for (i, donor) in donors.drain(..).enumerate() {
            place(&mut slots, donor);
            if i + 1 == slots.len() * 4 / 5 {
                let mut larger = Vec::new();
                larger.resize_with(slots.len() * 2, || None);
                for entry in slots.into_iter().flatten() {
                    place(&mut larger, entry);
                }
                slots = larger;
            }
        }
        donors.extend(slots.into_iter().flatten());
        Self(donors)
    }

    pub(super) fn contribute(&mut self, item: usize, requested: i32) -> i32 {
        if requested <= 0 {
            return 0;
        }
        let off_map: i64 = self
            .0
            .iter()
            .filter(|d| !d.current)
            .map(|d| i64::from(d.base.amount(item)))
            .sum();
        let fraction = f64::from(requested) / off_map.max(1) as f64;
        let mut remaining = requested;
        let mut local = None;
        for donor in &mut self.0 {
            if donor.current {
                local = Some(&mut *donor.base);
                continue;
            }
            let have = donor.base.amount(item);
            let share = (fraction * f64::from(have)).ceil() as i32;
            let used = remaining.min(share).min(have);
            if used > 0 {
                donor.base.adjust(item, -used);
                remaining -= used;
                if remaining == 0 {
                    return requested;
                }
            }
        }
        if let Some(core) = local {
            let used = remaining.min(core.amount(item));
            if used > 0 {
                core.adjust(item, -used);
                remaining -= used;
            }
        }
        requested - remaining
    }
}

#[cfg(test)]
mod tests;
