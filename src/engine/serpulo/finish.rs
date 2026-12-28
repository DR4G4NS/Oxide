//! Before decoration the generator closes the dark rim, filters
//! the floor and wall layers independently and fills isolated caves.
use super::{
    rooms::{Layout, Point},
    Landscape,
};
use crate::game::{astar::neighbors, content::block_navigation};

impl Landscape {
    pub(super) fn seal(&mut self, border: &[u8]) {
        let n = self.area.size as usize;
        for (i, t) in self.tiles.iter_mut().enumerate() {
            if border[i] > 0 || neighbors(n, n, i).any(|j| border[j] > 0) {
                t.block = t.surface().wall;
            }
        }
    }

    /// The integer points strictly inside a disc of radius 2 form
    /// a 3 by 3 square. Neither layer is read back until all cells finish.
    pub(super) fn filter(&mut self) {
        let mut next = self.tiles.clone();
        let last = self.area.size - 1;
        for (i, t) in next.iter_mut().enumerate() {
            let (x, y) = self.point(i);
            let mut floor = [0i16; 9];
            let mut walls = [0i16; 9];
            let mut count = 0;
            for v in (y - 1).max(0)..=(y + 1).min(last) {
                for u in (x - 1).max(0)..=(x + 1).min(last) {
                    let a = self.at(u, v);
                    floor[count] = a.floor;
                    walls[count] = a.block;
                    count += 1;
                }
            }
            floor[..count].sort_unstable();
            walls[..count].sort_unstable();
            t.block = walls[count / 2];
            t.floor = floor[count / 2];
        }
        self.tiles = next;
    }

    pub(super) fn close_caves(&mut self, start: Point) {
        let n = self.area.size as usize;
        let first = self.index(start.0, start.1);
        let mut reachable = vec![false; self.tiles.len()];
        let mut todo = vec![first];
        reachable[first] = true;
        while let Some(i) = todo.pop() {
            for j in neighbors(n, n, i) {
                if !reachable[j] && self.tiles[j].block == 0 {
                    reachable[j] = true;
                    todo.push(j);
                }
            }
        }
        for (t, open) in self.tiles.iter_mut().zip(reachable) {
            if !open && t.block == 0 {
                t.block = t.surface().wall;
            }
        }
    }

    pub(super) fn panels(&mut self) {
        for i in 0..self.tiles.len() {
            if !self.tiles[i].surface().surface {
                continue;
            }
            let (x, y) = self.point(i);
            let (u, v) = (x % 20, y % 20);
            if !matches!(u, 0 | 19) && !matches!(v, 0 | 19) {
                continue;
            }
            let (a, b) = ((x / 20) as f32, (y / 20) as f32);
            if self.noise(a, b, 1, 1., 0.2f32.into()) <= 0.63
                || self.noise(a, b + 999., 1, 1., 200.) <= 0.6
            {
                continue;
            }
            let paint = self.noise((x + 0x231523) as f32, y as f32, 1, 1., 40.);
            if self.random.next_double() < paint.into() {
                self.tiles[i].floor = if (u - 10).pow(2) + (v - 10).pow(2) > 144 {
                    139
                } else {
                    138
                };
            }
            if block_navigation(self.tiles[i].block).solid && self.random.next_double() < 0.7 {
                self.tiles[i].block = 142;
            }
        }
    }

    pub(super) fn dress(&mut self, layout: &Layout) {
        let n = self.area.size as usize;
        for i in 0..self.tiles.len() {
            let (x, y) = self.point(i);
            let (u, v) = (x as f32, y as f32);
            let mut t = self.tiles[i];
            match t.floor {
                79 if f64::from((0.5 - self.noise(u - 90., v, 4, 0.8, 65.)).abs()) > 0.02 => {
                    t.floor = 77
                }
                40 if (0.5 - self.noise(u - 40., v, 2, 0.7, 80.)).abs() > 0.25
                    && (0.5 - self.noise(u, v + f32::from(self.area.id) * 10., 1, 1., 60.))
                        .abs()
                        > 0.41
                    && layout
                        .centers
                        .iter()
                        .all(|&(a, b)| (a - x).pow(2) + (b - y).pow(2) >= 900) =>
                {
                    t.floor = 28
                }
                37 if f64::from((0.5 - self.noise(u - 90., v, 4, 0.8, 80.)).abs()) > 0.035 => {
                    t.floor = 36
                }
                37 => {
                    t.ore = 0;
                    if neighbors(n, n, i)
                        .filter(|&j| matches!(self.tiles[j].floor, 37 | 38))
                        .count()
                        == 4
                    {
                        t.floor = 38;
                    }
                }
                _ => {}
            }
            let clear = neighbors(n, n, i)
                .filter(|&j| self.tiles[j].block == 0)
                .count();
            if self.random.next_double() < 0.0075
                && clear != 0
                && (matches!(t.block, 84 | 85)
                    || (clear == 4
                        && t.block == 0
                        && t.floor == 73
                        && self.random.next_double() < 0.03))
            {
                t.block = if self.random.next_double() < 0.5 {
                    106
                } else {
                    105
                };
            }
            if clear == neighbors(n, n, i).count()
                && self.random.next_double() < 0.01
                && t.surface().surface
                && t.block == 0
            {
                t.block = match t.floor {
                    77 | 79 => 107,
                    _ => t.surface().decoration,
                };
            }
            self.tiles[i] = t;
        }
    }
}
