//! Serpulo's numbered sectors. Projection and terrain are independent
//! of the map stream. Every user of a sector sees the same planetary
//! coordinates, even after the original sector is captured or lost.
mod border;
mod deposits;
mod finish;
mod rooms;
mod ruins;
pub(crate) mod sector;
mod terrain;
#[cfg(test)]
mod tests;

use super::{arc_rand::ArcRand, simplex::sample3};
use std::sync::LazyLock;

#[derive(Clone, Copy)]
pub(crate) struct Region {
    id: u16,
    pub(crate) size: i32,
    sides: i32,
    rotation: f32,
    pub(crate) threat: f32,
    center: [f32; 3],
    right: [f32; 3],
    top: [f32; 3],
}

static REGIONS: LazyLock<Vec<Option<Region>>> = LazyLock::new(|| {
    let mut list = vec![None; 272];
    for row in include_str!("sectors.tsv").lines().skip(1) {
        let mut v = row.split_ascii_whitespace();
        let id: u16 = v.next().unwrap().parse().unwrap();
        let size = v.next().unwrap().parse().unwrap();
        let sides = v.next().unwrap().parse().unwrap();
        let mut f = || v.next().unwrap().parse::<f32>().unwrap();
        list[id as usize] = Some(Region {
            id,
            size,
            sides,
            rotation: f(),
            threat: f(),
            center: std::array::from_fn(|_| f()),
            right: std::array::from_fn(|_| f()),
            top: std::array::from_fn(|_| f()),
        });
    }
    list
});

pub(crate) fn region(id: u16) -> Option<&'static Region> {
    REGIONS.get(id as usize)?.as_ref()
}

impl Region {
    fn project(&self, x: f32, y: f32) -> [f32; 3] {
        let u = (x - 0.5) * 2.;
        let v = (y - 0.5) * 2.;
        std::array::from_fn(|k| self.center[k] + self.right[k] * u + self.top[k] * v)
    }
}

#[derive(Clone, Copy, Default)]
struct Surface {
    wall: i16,
    decoration: i16,
    liquid: bool,
    water: bool,
    surface: bool,
    deep: bool,
}

static FLOORS: LazyLock<Vec<Surface>> = LazyLock::new(|| {
    let mut table = vec![Surface::default(); crate::game::content::BLOCK_COUNT];
    for row in include_str!("floors.tsv").lines().skip(1) {
        let a: Vec<_> = row.split_ascii_whitespace().collect();
        table[a[0].parse::<usize>().unwrap()] = Surface {
            wall: a[1].parse().unwrap(),
            decoration: a[2].parse().unwrap(),
            liquid: a[3] == "true",
            water: a[4] == "true",
            surface: a[5] == "true",
            deep: a[6] == "true",
        };
    }
    table
});

#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Tile {
    floor: i16,
    block: i16,
    ore: i16,
}

impl Tile {
    fn surface(self) -> Surface {
        FLOORS[self.floor as usize]
    }
}

struct Landscape {
    area: &'static Region,
    seed: i32,
    random: ArcRand,
    tiles: Vec<Tile>,
}

impl Landscape {
    fn new(region: &'static Region, offset: i32) -> Self {
        Self {
            area: region,
            seed: offset,
            random: ArcRand::new(i64::from(offset.wrapping_add(i32::from(region.id)))),
            tiles: vec![Tile::default(); (region.size * region.size) as usize],
        }
    }
    fn index(&self, x: i32, y: i32) -> usize {
        (y * self.area.size + x) as usize
    }
    fn inside(&self, x: i32, y: i32) -> bool {
        (0..self.area.size).contains(&x) && (0..self.area.size).contains(&y)
    }
    fn point(&self, i: usize) -> (i32, i32) {
        let side = self.area.size as usize;
        ((i % side) as i32, (i / side) as i32)
    }
    fn at(&self, x: i32, y: i32) -> Tile {
        self.tiles[self.index(x, y)]
    }
    fn noise(&self, x: f32, y: f32, octaves: u32, falloff: f64, scale: f64) -> f32 {
        // The planet generator projects these local offsets directly.
        let p = self.area.project(x, y).map(|v| v * 5.);
        sample3(self.seed, octaves, falloff, scale.recip(), p)
    }
}

impl Landscape {
    /// The observer is empty in a live game. Differential tests inspect
    /// every intermediate layer and the state of the private RNG.
    fn shape(&mut self, mut observe: impl FnMut(&Self)) -> (rooms::Layout, Vec<u8>) {
        self.initial();
        self.smooth(4);
        self.distort(10., 12.);
        let border: Vec<_> = (0..self.tiles.len())
            .map(|i| {
                let (x, y) = self.point(i);
                self.area.darkness(x, y).min(255) as u8
            })
            .collect();
        let layout = self.rooms(&border);

        observe(self);
        self.distort(10., 6.);
        observe(self);
        self.deposits(&layout);
        observe(self);
        self.seal(&border);
        observe(self);
        self.filter();
        observe(self);
        self.close_caves(layout.spawn);
        observe(self);
        self.panels();
        observe(self);
        self.dress(&layout);
        observe(self);
        (layout, border)
    }
}
