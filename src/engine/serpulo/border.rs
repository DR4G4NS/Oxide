//! The irregular sector rim uses the legacy 2D gradient field. This is
//! separate from the 3D simplex field for elevation and biomes.
use super::{LazyLock, Region};
use crate::game::{arc_angle, arc_cos, arc_sin};

struct Border {
    permutation: [usize; 256],
    directions: [[f64; 2]; 256],
}

static BORDER: LazyLock<Border> = LazyLock::new(|| {
    let mut border = Border {
        permutation: [0; 256],
        directions: [[0., 0.]; 256],
    };
    for (index, row) in include_str!("borders.tsv").lines().skip(1).enumerate() {
        let mut v = row.split_ascii_whitespace();
        border.permutation[index] = v.next().unwrap().parse().unwrap();
        border.directions[index] = std::array::from_fn(|_| v.next().unwrap().parse().unwrap());
    }
    border
});

fn field(x: f32, y: f32, scale: f32, amplitude: f64) -> f32 {
    let x = f64::from(x / scale) + 256.;
    let y = f64::from(y / scale) + 256.;
    let border = &*BORDER;
    let dx = x.fract();
    let dy = y.fract();
    let blend = |a: f64, b: f64, t: f64| a + t * t * (3. - t - t) * (b - a);
    let row = |j: usize| {
        let corner = |i: usize| {
            let lookup = |u| border.permutation[u & 255];
            let n = lookup(lookup(x as usize + i) + y as usize + j);
            let [u, v] = border.directions[n];
            u * (dx - i as f64) + v * (dy - j as f64)
        };
        blend(corner(0), corner(1), dx)
    };
    (blend(row(0), row(1), dy) * amplitude) as f32 * 0.5
}

fn polar(angle: f32, length: f32) -> (f32, f32) {
    let radians = angle.to_radians();
    (arc_cos(radians) * length, arc_sin(radians) * length)
}

impl Region {
    pub(crate) fn rim(&self, x: i32, y: i32) -> i32 {
        self.rim_at(x, y, self.size, self.size)
    }

    pub(crate) fn rim_at(&self, x: i32, y: i32, width: i32, height: i32) -> i32 {
        let half = self.size / 2;
        let (u, v) = ((x - width / 2) as f32, (y - height / 2) as f32);
        let offset = self.rotation + 90.;
        let angle = arc_angle(-u, -v) + offset;
        let step = 360. / self.sides as f32;
        let start = (angle / step).trunc() * step;
        let (a, b) = polar(start, half as f32);
        let (c, d) = polar(start + step, half as f32);
        let (co, si) = polar(offset, 1.);
        let (rx, ry) = (u * co - v * si - a, u * si + v * co - b);
        let (dx, dy) = (c - a, d - b);
        let distance = (rx * dy - ry * dx).abs() / (dx * dx + dy * dy).sqrt();
        let variation = field(x as f32, y as f32, 11., 7.) + field(x as f32, y as f32, 22., 15.);
        let depth = distance / 3f32.sqrt() - 1. + variation;
        ((depth - (half - 5) as f32) as i32).max(0)
    }

    pub(super) fn darkness(&self, x: i32, y: i32) -> i32 {
        let dx = x.min(self.size - 1 - x);
        let dy = y.min(self.size - 1 - y);
        self.rim(x, y).max((2 - dx.min(dy)) * 2)
    }
}
