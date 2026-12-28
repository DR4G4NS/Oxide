//! Rivers and ore patches. Channel depth is evaluated in two passes
//! before ore is drawn. A scrap deposit may independently expose metal.
use super::{rooms::Layout, Landscape, Tile};
use crate::engine::{
    map_filters::noise::ridges,
    simplex::{sample2, sample3},
};
use crate::game::{campaign::grid, content::block_navigation, within};

impl Tile {
    fn shallow(self) -> bool {
        matches!(self.floor, 25..=27)
    }
}

impl Landscape {
    fn rivers(&mut self, layout: &Layout) {
        let (a, b) = layout.spawn;
        for i in 0..self.tiles.len() {
            let t = self.tiles[i];
            if t.surface().liquid || matches!(t.floor, 73..=75) || block_navigation(t.block).solid {
                continue;
            }
            let (x, y) = self.point(i);
            let x = x as f32;
            let y = y as f32;
            let width = sample2(self.area.id.into(), 2, 0.6, 1. / 7., x.into(), y.into()) * 0.1;
            let p = self.area.project(x, y);
            let slope = ridges(2, p.map(f64::from), 1, 0.5, 1. / 55.) + width;
            let clearance = width * 44. - 2.;
            let close = |r: f32| within(x, y, a as f32, b as f32, r + clearance);
            if slope > 0.17 && !close(12.) {
                let clean = matches!(t.floor, 39 | 72);
                self.tiles[i].floor = match (clean, slope > 0.17 + 0.1 && !close(15.)) {
                    (true, true) => 22,
                    (true, false) => 26,
                    (false, true) => 23,
                    (false, false) => 25,
                };
            }
        }
    }

    fn deepen(&mut self, offshore: bool) {
        let radius: i32 = if offshore { 2 } else { 3 };
        'cell: for i in 0..self.tiles.len() {
            let t = self.tiles[i];
            if !t.surface().liquid || t.shallow() == offshore || (offshore && t.surface().deep) {
                continue;
            }
            let (x, y) = self.point(i);
            for dx in -radius..=radius {
                for dy in -radius..=radius {
                    if dx * dx + dy * dy > radius * radius || !self.inside(x + dx, y + dy) {
                        continue;
                    }
                    let other = self.at(x + dx, y + dy);
                    let boundary = if offshore {
                        other.shallow()
                    } else {
                        other.block != 0
                    };
                    if !other.surface().liquid || boundary {
                        continue 'cell;
                    }
                }
            }
            self.tiles[i].floor = match (offshore, t.floor) {
                (false, 25) | (true, 23) => 23,
                (false, _) => 22,
                (true, 22) => 21,
                (true, _) => 23,
            };
        }
    }

    /// Latitude and a low-frequency planetary field decide which
    /// deposits are possible. Each extra vein consumes one random draw.
    pub(super) fn composition(&mut self) -> Vec<(i16, f32)> {
        let cell = grid::get(&format!("serpulo-{}", self.area.id)).unwrap();
        let [x, y, z] = cell.position;
        let mut ores = vec![167, 168];
        for (offset, (id, density)) in [(170, 0.25), (171, 0.5), (172, 0.7)]
            .into_iter()
            .enumerate()
        {
            if id == 172 && self.area.id == 218 {
                continue;
            }
            let concentration = sample3(self.seed, 2, 0.5, 1., [x + offset as f32, y, z]);
            if concentration * 0.5 + y.abs() > density * 1.3 {
                ores.push(id);
            }
        }
        if self.random.next_double() < 0.25 {
            ores.push(169);
        }
        ores.into_iter()
            .enumerate()
            .map(|(j, id)| {
                let threshold = self.uniform(-0.1, 0.01) - j as f32 * 0.01 + y.abs() * 0.04;
                (id, threshold)
            })
            .collect()
    }

    pub(super) fn deposits(&mut self, layout: &Layout) {
        self.rivers(layout);
        self.deepen(false);
        if layout.naval {
            self.deepen(true);
        }
        let ores = self.composition();
        for i in 0..self.tiles.len() {
            if !self.tiles[i].surface().surface {
                continue;
            }
            let (x, y) = self.point(i);
            let x = (x - 4) as f32;
            let y = (y + 23) as f32;
            for (j, &(ore, threshold)) in ores.iter().enumerate().rev() {
                let offset = (999 * j) as f32;
                let band = self.noise(x, y + offset, 2, 0.7, (40 + 2 * j) as f64);
                if f64::from((0.5 - band).abs()) <= f64::from(0.22f32) + j as f64 * 0.01 {
                    continue;
                }
                let vein = self.noise(x, y - offset, 1, 1., (30 + 4 * j) as f64);
                if (0.5 - vein).abs() > 0.37 + threshold {
                    self.tiles[i].ore = ore;
                    if ore == 169 && self.random.next_double() < 0.33 {
                        self.tiles[i].floor = 131;
                    }
                    break;
                }
            }
        }
    }
}
