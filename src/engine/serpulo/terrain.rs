use super::{sample3, Landscape, LazyLock, Tile};
use crate::engine::map_filters::noise::ridges;

static BIOMES: LazyLock<[[i16; 13]; 13]> = LazyLock::new(|| {
    let mut cells = include_str!("biomes.tsv")
        .lines()
        .skip(1)
        .flat_map(str::split_ascii_whitespace);
    std::array::from_fn(|_| std::array::from_fn(|_| cells.next().unwrap().parse().unwrap()))
});

impl Landscape {
    pub(super) fn surface_tile(&self, position: [f32; 3]) -> Tile {
        let [x, y, z] = position.map(|v| v * 5.);
        let scale = f64::from(1f32 / 3.);
        let altitude = sample3(self.seed, 7, 0.5, scale, [x, y + 42.7, z]) * 1.01;
        let height = ((f64::from(altitude).powf(f64::from(2.3f32)) as f32) + 0.04) / 1.04;
        let latitude = ((2. * y).abs() / 5.).min(1.);
        let climate = sample3(self.seed, 7, 0.56, scale, [x, y + 999. - 0.1, z]);
        let temp = latitude + (climate - latitude) * 0.5;
        let bin = |n: f32| ((n * 13.) as usize).min(12);
        let mut floor = BIOMES[bin(temp)][bin((height * 1.2).clamp(0., 1.))];
        // Only the moss biomes can form shale deposits.
        if matches!(floor, 77 | 79) {
            let [a, b, c] = position;
            let d = (a * a + b * b + (c - 1.) * (c - 1.)).sqrt();
            let tar = sample3(self.seed, 4, f64::from(0.55f32), 0.5, [x, y + 999., z]);
            if tar * 0.3 + d * 0.2 > 0.5 {
                floor = 76;
            }
        }
        let mut tile = Tile {
            floor,
            ..Default::default()
        };
        let ridge = ridges(
            self.seed.wrapping_add(1),
            position.map(f64::from),
            2,
            0.5,
            22.,
        );
        if f64::from(ridge) <= 0.31 {
            tile.block = tile.surface().wall;
        }
        tile
    }

    pub(super) fn initial(&mut self) {
        let side = self.area.size;
        for y in 0..side {
            for x in 0..side {
                let p = self
                    .area
                    .project(x as f32 / side as f32, y as f32 / side as f32);
                let i = self.index(x, y);
                self.tiles[i] = self.surface_tile(p);
            }
        }
    }

    /// Radius three with a strict boundary is precisely the 5x5 square.
    /// Including the centre unifies birth (>16) and survival (>=16).
    /// Count walls in two 1D passes, with solid cells beyond each edge.
    pub(super) fn smooth(&mut self, rounds: usize) {
        let side = self.area.size as usize;
        let mut solid: Vec<_> = self.tiles.iter().map(|t| u8::from(t.block != 0)).collect();
        let mut rows = vec![0; solid.len()];
        for _ in 0..rounds {
            for y in 0..side {
                let offset = y * side;
                let mut sum = 2 + solid[offset] + solid[offset + 1] + solid[offset + 2];
                for x in 0..side {
                    rows[offset + x] = sum;
                    sum -= if x < 2 { 1 } else { solid[offset + x - 2] };
                    sum += if x + 3 >= side {
                        1
                    } else {
                        solid[offset + x + 3]
                    };
                }
            }
            for y in 0..side {
                for x in 0..side {
                    let i = y * side + x;
                    let at = |k: i32| {
                        if (0..side as i32).contains(&k) {
                            rows[k as usize * side + x]
                        } else {
                            5
                        }
                    };
                    let row = y as i32;
                    solid[i] = u8::from(
                        at(row - 2) + at(row - 1) + at(row) + at(row + 1) + at(row + 2) > 16,
                    );
                }
            }
        }
        for (t, b) in self.tiles.iter_mut().zip(solid) {
            t.block = if b == 0 { 0 } else { t.surface().wall };
        }
    }

    pub(super) fn distort(&mut self, scale: f64, amplitude: f32) {
        let mut next = self.tiles.clone();
        for (i, cell) in next.iter_mut().enumerate() {
            let (x, y) = self.point(i);
            let sample = |v, dx: i32, dy: i32| {
                let n = self.noise((x + dx) as f32, (y + dy) as f32, 1, 1., scale);
                ((v as f32 + n * amplitude - amplitude * 0.5) as i32).clamp(0, self.area.size - 1)
            };
            let at = self.at(sample(x, -155, -200), sample(y, 155, 155));
            cell.floor = at.floor;
            cell.block = at.block;
        }
        self.tiles = next;
    }
}
