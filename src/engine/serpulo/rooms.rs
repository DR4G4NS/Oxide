//! Rooms, land passages and navigable channels. All random choices use
//! the sector's private stream. Each pair of rooms is directed.
use super::{Landscape, Tile};
use crate::game::{arc_cos, arc_sin, astar, content::block_navigation, offset_degrees};

pub(super) type Point = (i32, i32);

#[derive(Debug)]
pub(super) struct Layout {
    pub spawn: Point,
    pub enemies: Vec<Point>,
    pub naval: bool,
    pub centers: Vec<Point>,
}

impl Tile {
    pub(super) fn solid(self) -> bool {
        block_navigation(self.block).solid || block_navigation(self.floor).solid
    }
}

fn rotate((x, y): (f32, f32), degrees: f32) -> (f32, f32) {
    let rad = degrees.to_radians();
    let (c, s) = (arc_cos(rad), arc_sin(rad));
    (c * x - s * y, s * x + c * y)
}

fn length(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

impl Landscape {
    pub(super) fn integer(&mut self, min: i32, max: i32) -> i32 {
        if min >= max {
            min
        } else {
            min + self.random.below((max - min + 1) as u32) as i32
        }
    }

    pub(super) fn uniform(&mut self, start: f32, end: f32) -> f32 {
        start + (end - start) * self.random.next_float()
    }

    fn home(&mut self) -> Point {
        let half = self.area.size / 2;
        let phase = self.integer(0, 359);
        let reach = self.area.size as f32 / 2.55 - self.integer(13, 23) as f32;
        for step in 0..72 {
            let (u, v) = offset_degrees((phase + step * 5) as f32, reach);
            let x = (half as f32 + u) as i32;
            let y = (half as f32 + v) as i32;
            let mut wet = 0;
            for dx in -5..=5 {
                for dy in -5..=5 {
                    if !self.inside(x + dx, y + dy) || self.at(x + dx, y + dy).surface().liquid {
                        wet += 1;
                    }
                }
            }
            if wet <= 4 || step == 71 {
                return (x, y);
            }
        }
        unreachable!()
    }

    fn clear_disc(&mut self, center: Point, radius: i32, channel: bool) {
        let side = self.area.size;
        for y in (center.1 - radius).max(0)..=(center.1 + radius).min(side - 1) {
            for x in (center.0 - radius).max(0)..=(center.0 + radius).min(side - 1) {
                let d = (x - center.0).pow(2) + (y - center.1).pow(2);
                if d >= radius * radius {
                    continue;
                }
                let i = self.index(x, y);
                let cell = &mut self.tiles[i];
                cell.block = 0;
                if channel && d < (radius - 1).pow(2) && !cell.surface().liquid {
                    cell.floor = if matches!(cell.floor, 39 | 72) {
                        26
                    } else {
                        25
                    };
                }
            }
        }
    }

    fn corridor(&mut self, from: Point, to: Point, water: bool, border: &[u8]) {
        let scale = f64::from((self.uniform(100., 140.) * 6.).recip());
        let radius = if water {
            self.integer(7, 11)
        } else {
            self.integer(3, 9)
        };
        let n = self.area.size as usize;
        let path = astar::route(
            n,
            n,
            self.index(from.0, from.1),
            self.index(to.0, to.1),
            |i| {
                if border[i] > 1 {
                    return None;
                }
                let tile = self.tiles[i];
                let penalty = if water {
                    if tile.solid() || !tile.surface().liquid {
                        70.
                    } else {
                        0.
                    }
                } else if tile.solid() {
                    50.
                } else {
                    0.
                };
                let (x, y) = self.point(i);
                Some(penalty + 500. * self.noise(x as f32, y as f32, 2, 0.4f32.into(), scale))
            },
        );
        for i in path {
            let p = self.point(i);
            if water && (p.0 - to.0).pow(2) + (p.1 - to.1).pow(2) <= (radius + 2).pow(2) {
                continue;
            }
            self.clear_disc(p, radius, water);
        }
    }

    fn connect(&mut self, from: Point, to: Point, water: bool, border: &[u8]) {
        let half = self.area.size as f32 * 0.5;
        let limit = half / 3f32.sqrt();
        let (mut u, mut v) = ((from.0 + to.0) as f32 * 0.5, (from.1 + to.1) as f32 * 0.5);
        let distance = length(u - from.0 as f32, v - from.1 as f32);
        self.random.next_float();
        let angle = self.random.next_float() * std::f32::consts::TAU;
        u = u + arc_cos(angle) * distance - half;
        v = v + arc_sin(angle) * distance - half;
        let size = u * u + v * v;
        if size > limit * limit {
            let ratio = (limit * limit / size).sqrt();
            u *= ratio;
            v *= ratio;
        }
        let bend = ((u + half) as i32, (v + half) as i32);
        self.corridor(from, bend, water, border);
        self.corridor(bend, to, water, border);
    }

    pub(super) fn rooms(&mut self, border: &[u8]) -> Layout {
        let half = self.area.size as f32 / 2.;
        let limit = half / 3f32.sqrt();
        let count = self.integer(2, 5);
        let mut rooms = vec![];
        for _ in 0..count {
            let angle = self.uniform(0., 360.);
            let (x, y) = rotate((self.uniform(0., limit / 1.3), 0.), angle);
            let radius = self.uniform(9., (limit - length(x, y)) * 0.5).min(30.) as i32;
            rooms.push((((half + x) as i32, (half + y) as i32), radius));
        }
        let threats = self.integer(1, (self.area.threat * 4.) as i32);
        let spawn = self.home();
        let start = rooms.len();
        rooms.push((spawn, self.integer(8, 15)));
        let mut enemies = vec![];
        for _ in 0..threats {
            let (x, y) = rotate(
                (spawn.0 as f32 - half, spawn.1 as f32 - half),
                180. + self.random.range(60.),
            );
            let loc = ((x + half) as i32, (y + half) as i32);
            enemies.push(loc);
            rooms.push((loc, self.integer(8, 16)));
        }
        for &(p, r) in &rooms {
            self.clear_disc(p, r, false);
        }
        let links = self.integer(count - 1, count + 3);
        let mut touched = std::collections::BTreeSet::new();
        for n in 0..links as usize + rooms.len() {
            let (a, b) = if n < links as usize {
                (
                    self.random.sequence_index(rooms.len()),
                    self.random.sequence_index(rooms.len()),
                )
            } else {
                (start, n - links as usize)
            };
            if a != b && touched.insert((a, b)) {
                self.connect(rooms[a].0, rooms[b].0, false, border);
            }
        }
        self.smooth(1);
        let mut open = 0;
        let mut water = 0;
        for t in &self.tiles {
            if t.block == 0 {
                open += 1;
                water += i32::from(t.surface().water);
            }
        }
        let naval = water as f32 / open as f32 >= 0.19;
        if naval {
            for &p in &enemies {
                self.connect(p, spawn, true, border);
            }
        }
        Layout {
            spawn,
            enemies,
            naval,
            centers: rooms.iter().map(|r| r.0).collect(),
        }
    }
}
