//! Tile visibility and permanent discovery use separate maps. Sources
//! are read from initialized content. Positions are tile centers.
pub(crate) mod codec;

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Vision {
    pub radius: f32,
    pub range: f32,
    pub multiplier: f32,
    pub discovery_time: f32,
}

struct Catalog {
    blocks: [Vision; 447],
    units: [i32; 70],
}

static DATA: LazyLock<Catalog> = LazyLock::new(|| {
    let mut catalog = Catalog {
        blocks: [Vision::default(); 447],
        units: [0; 70],
    };
    for line in include_str!("fog.tsv")
        .lines()
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
    {
        let mut columns = line.split('\t');
        let kind = columns.next().unwrap();
        let index = columns.next().unwrap().parse::<usize>().unwrap();
        let mut number = || columns.next().unwrap().parse::<f32>().unwrap();
        match kind {
            "unit" => catalog.units[index] = number() as i32,
            "block" => {
                catalog.blocks[index] = Vision {
                    radius: number(),
                    range: number(),
                    multiplier: number(),
                    discovery_time: number(),
                }
            }
            _ => unreachable!("unexpected vision source"),
        }
    }
    catalog
});

pub(crate) fn block(id: i16) -> Vision {
    DATA.blocks.get(id as usize).copied().unwrap_or_default()
}

pub(crate) fn unit(id: i16) -> i32 {
    DATA.units.get(id as usize).copied().unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Disc {
    pub x: i32,
    pub y: i32,
    pub radius: i32,
}

pub(crate) type Sources = BTreeMap<u8, BTreeSet<Disc>>;

/// Flat tile IDs allow both the map stream and the rasterizer to write
/// consecutive runs without storing a hash entry for every visible cell.
#[derive(Debug, Default)]
struct Mask(Vec<u64>);

impl Mask {
    fn new(size: usize) -> Self {
        Self(vec![0; size.div_ceil(64)])
    }

    fn get(&self, index: usize) -> bool {
        self.0
            .get(index >> 6)
            .is_some_and(|word| word & (1u64 << (index & 63)) != 0)
    }

    fn set(&mut self, mut start: usize, end: usize) -> bool {
        let mut changed = false;
        while start < end {
            let word = &mut self.0[start >> 6];
            let len = (end - start).min(64 - (start & 63));
            let bits = (u64::MAX >> (64 - len)) << (start & 63);
            changed |= *word & bits != bits;
            *word |= bits;
            start += len;
        }
        changed
    }

    /// Solid midpoint disk. For each octant pair, emit the two symmetric
    /// spans as inclusive tile intervals before clipping at the map edge.
    fn reveal(&mut self, width: i32, height: i32, source: Disc) -> bool {
        let mut changed = false;
        let mut span = |dy: i32, half: i32| {
            let row = source.y + dy;
            if (0..height).contains(&row) {
                let base = row * width;
                let left = (source.x - half).clamp(0, width);
                let right = (source.x + half + 1).clamp(0, width);
                changed |= self.set((base + left) as usize, (base + right) as usize);
            }
        };
        let (mut x, mut y) = (0, source.radius);
        let mut decision = 3 - 2 * y;
        while x <= y {
            span(x, y);
            if x != 0 {
                span(-x, y);
            }
            if x != y {
                span(y, x);
                span(-y, x);
            }
            if decision >= 0 {
                decision += 4 * (x - y) + 10;
                y -= 1;
            } else {
                decision += 4 * x + 6;
            }
            x += 1;
        }
        changed
    }
}

#[derive(Debug, Default)]
struct TeamView {
    explored: Mask,
    live: Mask,
    sources: BTreeSet<Disc>,
    elapsed: f32,
    pending: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Fog {
    width: i32,
    height: i32,
    teams: BTreeMap<u8, TeamView>,
    static_enabled: bool,
}

impl Fog {
    pub(crate) fn initialized(&self) -> bool {
        self.width > 0 && self.height > 0
    }
    pub fn discovered(&self, team: u8, x: i32, y: i32) -> bool {
        (0..self.width).contains(&x)
            && (0..self.height).contains(&y)
            && self
                .teams
                .get(&team)
                .is_some_and(|v| v.explored.get((x + y * self.width) as usize))
    }

    pub fn visible(&self, team: u8, x: f32, y: f32) -> bool {
        let Some(view) = self.teams.get(&team) else {
            return false;
        };
        let x = ((x / 8. + 0.5).floor() as i32).clamp(0, self.width - 1);
        let y = ((y / 8. + 0.5).floor() as i32).clamp(0, self.height - 1);
        view.live.get((x + y * self.width) as usize)
    }

    pub fn sees_unit(&self, team: u8, x: f32, y: f32, hit_size: f32) -> bool {
        if hit_size <= 16. {
            return self.visible(team, x, y);
        }
        let r = hit_size / 2.;
        [
            (-r, -r),
            (0., -r),
            (r, -r),
            (-r, 0.),
            (r, 0.),
            (-r, r),
            (0., r),
            (r, r),
        ]
        .into_iter()
        .any(|(dx, dy)| self.visible(team, x + dx, y + dy))
    }

    /// New discoveries take effect as soon as a source moves. Refresh the
    /// live field at most once per 40 ms of game time after the initial draw.
    pub fn update(
        &mut self,
        width: i32,
        height: i32,
        mut now: Sources,
        explore: bool,
        delta: f32,
    ) -> bool {
        if width <= 0 || height <= 0 || width.saturating_mul(height) > 4_000_000 {
            return false;
        }
        if (width, height) != (self.width, self.height) {
            *self = Self {
                width,
                height,
                ..Self::default()
            };
        }
        let mut changed = false;
        let initial = explore && !self.static_enabled;
        self.static_enabled = explore;
        let area = (width * height) as usize;
        for team in now.keys() {
            if let std::collections::btree_map::Entry::Vacant(entry) = self.teams.entry(*team) {
                entry.insert(TeamView {
                    explored: Mask::new(area),
                    ..Default::default()
                });
                changed |= explore;
            }
        }
        for (&team, view) in &mut self.teams {
            let sources = now.remove(&team).unwrap_or_default();
            view.elapsed += delta;
            if initial || sources != view.sources {
                if explore {
                    for &disc in &sources {
                        if initial || !view.sources.contains(&disc) {
                            changed |= view.explored.reveal(width, height, disc);
                        }
                    }
                }
                view.pending = true;
                view.sources = sources;
            }
            if view.pending && (view.live.0.is_empty() || view.elapsed > 2.4) {
                if view.live.0.is_empty() {
                    view.live = Mask::new(area)
                } else {
                    view.live.0.fill(0);
                }
                for &disc in &view.sources {
                    if disc.radius > 0 {
                        view.live.reveal(width, height, disc);
                    }
                }
                view.elapsed = 0.;
                view.pending = false;
            }
        }
        changed
    }
}
