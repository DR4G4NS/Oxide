//! Traversal order of a team's spatial index. Capped abilities take a
//! bounded sample before ranking it, so a global sort changes the result.
use crate::network::world::DynamicWorld;

pub(crate) use crate::state::physics::Entry;

#[derive(Clone, Copy)]
pub(super) struct Region {
    left: f32,
    bottom: f32,
    width: f32,
    height: f32,
}

impl Region {
    fn quadrant<T>(&self, t: &Entry<T>) -> Option<usize> {
        let side = |coord: f32, mid: f32| {
            let low = coord - t.size * 0.5;
            if low > mid {
                Some(1)
            } else if low + t.size < mid {
                Some(0)
            } else {
                None
            }
        };
        let column = side(t.x, self.left + self.width * 0.5)?;
        let row = side(t.y, self.bottom + self.height * 0.5)?;
        Some((1 - row) * 2 + column)
    }

    fn child(self, i: usize) -> Self {
        let width = self.width * 0.5;
        let height = self.height * 0.5;
        Self {
            width,
            height,
            left: self.left + if i % 2 == 1 { width } else { 0. },
            bottom: self.bottom + if i < 2 { height } else { 0. },
        }
    }
}

impl Region {
    fn bounds(world: &DynamicWorld, margin: f32) -> Self {
        Self {
            left: -margin,
            bottom: -margin,
            width: world.width as f32 * 8. + 2. * margin,
            height: world.height as f32 * 8. + 2. * margin,
        }
    }

    fn overlaps<T>(&self, entry: &Entry<T>) -> bool {
        let left = entry.x - entry.size * 0.5;
        let bottom = entry.y - entry.size * 0.5;
        self.left < left + entry.size
            && self.left + self.width > left
            && self.bottom < bottom + entry.size
            && self.bottom + self.height > bottom
    }
}

/// A physics fill distributes the entire input in one stable pass.
/// Incremental spatial indexes re-bucket the first five entries using
/// swap removal, keeping later arrivals in their original sequence.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Team,
    Buildings,
    Formation,
    Physics,
}

pub(crate) struct Index {
    region: Region,
    children: Vec<Self>,
    residents: Vec<usize>,
}

impl Index {
    fn build<T>(world: &DynamicWorld, units: &[Entry<T>], mode: Mode) -> Self {
        let region = Region::bounds(
            world,
            if matches!(mode, Mode::Formation | Mode::Buildings) {
                0.
            } else {
                250.
            },
        );
        let entries = (0..units.len())
            .filter(|&i| mode == Mode::Physics || region.overlaps(&units[i]))
            .collect();
        Self::partition(units, region, entries, mode)
    }

    fn partition<T>(
        units: &[Entry<T>],
        region: Region,
        mut residents: Vec<usize>,
        mode: Mode,
    ) -> Self {
        const CAPACITY: usize = 5;
        let min_size = if mode == Mode::Formation { 0. } else { 10. };
        let mut children = Vec::new();
        if residents.len() > CAPACITY && region.width > min_size && region.height > min_size {
            let mut branches: [Vec<usize>; 4] = Default::default();
            let tail = if mode == Mode::Physics {
                std::mem::take(&mut residents)
            } else {
                residents.split_off(CAPACITY)
            };
            let mut i = 0;
            while i < residents.len() {
                if let Some(j) = region.quadrant(&units[residents[i]]) {
                    branches[j].push(residents.swap_remove(i));
                } else {
                    i += 1;
                }
            }
            for index in tail {
                if let Some(j) = region.quadrant(&units[index]) {
                    branches[j].push(index);
                } else {
                    residents.push(index);
                }
            }
            for (i, branch) in branches.into_iter().enumerate() {
                if !branch.is_empty() {
                    children.push(Self::partition(units, region.child(i), branch, mode));
                }
            }
        }
        Self {
            region,
            children,
            residents,
        }
    }

    pub(crate) fn team<T>(world: &DynamicWorld, units: &[Entry<T>]) -> Self {
        Self::build(world, units, Mode::Team)
    }
    /// BlockIndexer uses the playable rectangle without the flying-unit margin.
    pub(crate) fn buildings<T>(world: &DynamicWorld, buildings: &[Entry<T>]) -> Self {
        Self::build(world, buildings, Mode::Buildings)
    }
    pub(super) fn physics<T>(world: &DynamicWorld, units: &[Entry<T>]) -> Self {
        Self::build(world, units, Mode::Physics)
    }
    pub(super) fn formation<T>(world: &DynamicWorld, units: &[Entry<T>]) -> Self {
        Self::build(world, units, Mode::Formation)
    }

    fn collect<T: Copy>(&self, units: &[Entry<T>], out: &mut Vec<Entry<T>>) {
        for branch in &self.children {
            branch.collect(units, out);
        }
        out.extend(self.residents.iter().map(|&i| units[i]));
    }

    /// The partition stays fixed for the pass. Members can move between
    /// successive queries, so test the current hitbox at each leaf.
    pub(crate) fn intersect<T>(&self, units: &[Entry<T>], a: &Entry<T>, out: &mut Vec<usize>) {
        for branch in &self.children {
            if branch.region.overlaps(a) {
                branch.intersect(units, a, out);
            }
        }
        let query = Region {
            left: a.x - a.size * 0.5,
            bottom: a.y - a.size * 0.5,
            width: a.size,
            height: a.size,
        };
        out.extend(
            self.residents
                .iter()
                .copied()
                .filter(|&i| query.overlaps(&units[i])),
        );
    }
}

pub(crate) fn order<T: Copy>(world: &DynamicWorld, units: Vec<Entry<T>>) -> Vec<Entry<T>> {
    let mut result = Vec::with_capacity(units.len());
    Index::build(world, &units, Mode::Team).collect(&units, &mut result);
    result
}

/// Groups.bullet builds its tree in one physics pass. Incremental insertion
/// can reverse the first few shots when a cell splits.
pub(crate) fn physics_order<T: Copy>(world: &DynamicWorld, units: Vec<Entry<T>>) -> Vec<Entry<T>> {
    let mut result = Vec::with_capacity(units.len());
    Index::physics(world, &units).collect(&units, &mut result);
    result
}
