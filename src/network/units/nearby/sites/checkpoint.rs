//! A JSON checkpoint needs the visit order and one bit for each node
//! with exactly five sites. Larger groups must split if geometry allows,
//! smaller groups must be leaves. Geometry always comes from the live map.
use super::{geometry, Bucket, Buildings, Entry, Region, CAPACITY, MIN_SIDE};
use crate::network::buildings::snapshot::is_batch_snapshot_supported;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct Layout {
    team: u8,
    positions: Vec<i32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    divided: Vec<bool>,
    /// Flagged centers in registration order. Older images have only
    /// tree traversal order and retain their rebuilt flag list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    synced: Vec<i32>,
}

pub(crate) fn valid(layers: &[Layout], within_map: impl Fn(i32) -> bool) -> bool {
    let mut teams = [false; 256];
    let mut seen = HashSet::new();
    layers.len() <= teams.len()
        && layers.iter().all(|layer| {
            !std::mem::replace(&mut teams[layer.team as usize], true)
                // At most 16 levels fit a map with signed 16-bit tile
                // coordinates. Each flag accounts for five sites at that depth.
                && layer.divided.len() <= layer.positions.len() / CAPACITY * 16
                && layer.synced.len() <= layer.positions.len()
                && layer.synced.iter().all(|&p| within_map(p))
                && layer
                    .positions
                    .iter()
                    .all(|&p| within_map(p) && seen.insert(p))
        })
}

impl Bucket {
    fn capture(&self, saved: &mut Layout) {
        if self.count == CAPACITY {
            saved.divided.push(self.branches.is_some());
        }
        if let Some(children) = &self.branches {
            for child in children.iter() {
                child.capture(saved);
            }
        }
        saved
            .positions
            .extend(self.local.iter().map(|site| site.value));
    }

    fn restore(
        bounds: Region,
        entries: Vec<Entry<i32>>,
        flags: &mut impl Iterator<Item = bool>,
    ) -> Option<Self> {
        let count = entries.len();
        let split = if count == CAPACITY {
            flags.next()?
        } else {
            count > CAPACITY && bounds.width > MIN_SIDE && bounds.height > MIN_SIDE
        };
        if !split {
            return Some(Self {
                count,
                local: entries,
                branches: None,
            });
        }
        if bounds.width <= MIN_SIDE || bounds.height <= MIN_SIDE {
            return None;
        }
        let mut local = Vec::new();
        let mut groups: [Vec<_>; 4] = Default::default();
        for site in entries {
            if let Some(q) = bounds.quadrant(&site) {
                groups[q].push(site);
            } else {
                local.push(site);
            }
        }
        let mut children: Box<[Self; 4]> = Box::default();
        for (q, group) in groups.into_iter().enumerate() {
            children[q] = Self::restore(bounds.child(q), group, flags)?;
        }
        Some(Self {
            count,
            local,
            branches: Some(children),
        })
    }
}

impl Buildings {
    pub(crate) fn snapshot(&self) -> Vec<Layout> {
        if !self.edited {
            return Vec::new();
        }
        self.teams
            .iter()
            .map(|(team, root)| {
                let mut saved = Layout {
                    team: *team,
                    ..Default::default()
                };
                root.capture(&mut saved);
                saved.synced.extend(
                    saved
                        .positions
                        .iter()
                        .copied()
                        .filter(|pos| is_batch_snapshot_supported(self.sites[pos].1)),
                );
                saved.synced.sort_by_cached_key(|pos| self.sites[pos].2);
                saved
            })
            .collect()
    }

    /// Validate every site against the rebuilt roster before replacing it.
    /// Old checkpoints and maps changed by a migration retain native order.
    pub(crate) fn resume(&mut self, layouts: &[Layout]) -> Option<()> {
        let mut registered = [false; 256];
        let mut teams = Vec::with_capacity(layouts.len());
        let mut sites = std::collections::HashMap::new();
        for layer in layouts {
            if std::mem::replace(&mut registered[usize::from(layer.team)], true) {
                return None;
            }
            let mut entries = Vec::with_capacity(layer.positions.len());
            let mut expected = HashSet::with_capacity(layer.synced.len());
            for &pos in &layer.positions {
                let &(old, block, registration) = self.sites.get(&pos)?;
                if !layer.synced.is_empty() && is_batch_snapshot_supported(block) {
                    expected.insert(pos);
                }
                if self.teams[old].0 != layer.team
                    || sites
                        .insert(pos, (teams.len(), block, registration))
                        .is_some()
                {
                    return None;
                }
                entries.push(geometry(pos, block));
            }
            // Validate membership before replacing the live index. The
            // next registration already exceeds every restored rank.
            if expected.len() != layer.synced.len() {
                return None;
            }
            for (rank, &pos) in layer.synced.iter().enumerate() {
                if !expected.remove(&pos) {
                    return None;
                }
                sites.get_mut(&pos)?.2 = rank as u64;
            }
            let mut flags = layer.divided.iter().copied();
            let root = Bucket::restore(self.bounds, entries, &mut flags)?;
            if flags.next().is_some() {
                return None;
            }
            teams.push((layer.team, root));
        }
        if sites.len() != self.sites.len() {
            return None;
        }
        self.teams = teams;
        self.sites = sites;
        self.edited = true;
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty() -> Buildings {
        Buildings {
            bounds: Region {
                left: 0.,
                bottom: 0.,
                width: 320.,
                height: 320.,
            },
            sites: Default::default(),
            next_registration: 0,
            teams: Vec::new(),
            edited: false,
        }
    }

    #[test]
    fn synced_registration_order_is_optional_and_restores_atomically() {
        let mut live = empty();
        for pos in [9, 6, 3] {
            live.register(2, pos, 345);
        }
        live.register(2, 12, 216);
        live.register(1, 15, 345);
        let before = live.snapshot();
        assert_eq!(before[0].synced, [9, 6, 3]);
        for bad in [
            vec![9, 6],
            vec![9, 9, 3],
            vec![9, 6, 15],
            vec![9, 6, 12],
            vec![9, 6, 18],
        ] {
            let mut edits = before.clone();
            edits[0].synced = bad;
            assert!(live.resume(&edits).is_none());
            assert_eq!(live.snapshot(), before);
        }
        let mut reversed = before.clone();
        reversed[0].synced.reverse();
        live.resume(&reversed).unwrap();
        assert_eq!(live.snapshot(), reversed);
        let mut old = before;
        for row in &mut old {
            row.synced.clear();
        }
        let json = serde_json::to_string(&old).unwrap();
        assert!(!json.contains("synced"));
        live.resume(&serde_json::from_str::<Vec<Layout>>(&json).unwrap())
            .unwrap();
        assert_eq!(live.snapshot(), reversed);
        live.register(2, 18, 345);
        assert_eq!(live.snapshot()[0].synced, [3, 6, 9, 18]);
    }

    #[test]
    fn spatial_targets_resume_rejects_unknown_or_ambiguous_membership_atomically() {
        let mut live = empty();
        // Two independent groups of six. At five survivors the old
        // split can persist down multiple levels within each quadrant.
        for offset in [2, 32] {
            for i in 0..6 {
                live.register(2, ((offset + i) << 16) | offset, 216);
            }
            live.retire((offset << 16) | offset);
        }
        live.register(4, (12 << 16) | 12, 216);
        live.register(3, (14 << 16) | 14, 216);
        live.retire((14 << 16) | 14);
        let original = live.snapshot();
        assert!(valid(&original, |_| true));
        assert!(original[0].divided.iter().filter(|&&v| v).count() >= 2);
        assert!(original[2].positions.is_empty());
        assert!(!valid(&original, |p| p != original[1].positions[0]));
        for error in 0..7 {
            let mut bad = original.clone();
            match error {
                0 => bad[0].positions[1] = bad[0].positions[0],
                1 => bad[0].positions[1] = (17 << 16) | 17,
                2 => bad[1].team = 8,
                3 => bad[0].divided.push(true),
                4 => {
                    bad[0].divided.pop();
                }
                5 => bad[1].positions.clear(),
                _ => bad[2].team = 4,
            }
            assert!(live.resume(&bad).is_none(), "invalid layout {error}");
            assert_eq!(live.snapshot(), original);
        }
        live.resume(&original).unwrap();
        assert_eq!(live.snapshot(), original);
        live.retire(original[0].positions[0]);
        live.retire(original[0].positions[5]);
        let collapsed = live.snapshot();
        assert!(collapsed[0].divided.is_empty());
        assert_eq!(collapsed[0].positions.len(), 8);
        live.resume(&collapsed).unwrap();
        assert_eq!(live.snapshot(), collapsed);
    }
}
