//! Terrain noise. The editor stores scales as floats but accumulates
//! the individual octaves in doubles.
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug)]
pub(super) struct Noise {
    pub(super) scale: f32,
    pub(super) octaves: f32,
    pub(super) falloff: f32,
    pub(super) threshold: f32,
    pub(super) tilt: f32,
}

impl Noise {
    pub(super) fn sample(&self, seed: i32, x: f32, y: f32) -> f32 {
        let y = f64::from(y + x * self.tilt + 10.);
        let x = f64::from(x + 10.);
        let mut frequency = f64::from(self.scale.recip());
        let mut weight = 1.;
        let mut sum = 0.;
        let mut total = 0.;
        for _ in 0..self.octaves.ceil() as u32 {
            let n =
                crate::engine::simplex::simplex_raw2d_seeded(seed, frequency * x, frequency * y);
            sum += (1. + n) * 0.5 * weight;
            total += weight;
            weight *= f64::from(self.falloff);
            frequency *= 2.;
        }
        (sum / total) as f32
    }
}

static GRADIENTS: LazyLock<Vec<[f64; 3]>> = LazyLock::new(|| {
    include_str!("gradients.tsv")
        .lines()
        .skip(1)
        .map(|row| {
            let mut values = row.split_ascii_whitespace();
            std::array::from_fn(|_| values.next().unwrap().parse().unwrap())
        })
        .collect()
});

fn cell(x: f64) -> (i32, f64, f64) {
    // Keep the lattice index inside signed integer range for large octaves.
    const EDGE: f64 = 1073741824.;
    let x = if x.abs() >= EDGE {
        2. * (x % EDGE) - EDGE.copysign(x)
    } else {
        x
    };
    let base = x as i32 - i32::from(x <= 0.);
    let t = x - f64::from(base);
    let cube = t * t * t;
    let fourth = cube * t;
    (base, t, 6. * (fourth * t) - 15. * fourth + 10. * cube)
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a * (1. - t) + b * t
}

/// Gradient noise with ridged multifractal weights. For a flat slice the
/// lattice z coordinate is zero and the out-of-plane gradients drop out.
pub(crate) fn ridges(
    seed: i32,
    position: [f64; 3],
    octaves: u32,
    persistence: f64,
    scale: f32,
) -> f32 {
    let mut point = position.map(|u| u * f64::from(scale));
    let mut height = 0.;
    let mut amplitude = 1.;
    let mut ridge_weight = 1.;
    let gradients = &*GRADIENTS;
    for band in 0..octaves {
        let [(i, x, tx), (j, y, ty), (k, z, tz)] = point.map(cell);
        let key = (seed.wrapping_add(band as i32) & i32::MAX) as i64 * 1013;
        let plane = |c: i32| {
            let row = |b: i32| {
                let vertex = |a: i32| {
                    let h = key
                        + i64::from(i + a) * 1619
                        + i64::from(j + b) * 31337
                        + i64::from(k + c) * 6971;
                    let [u, v, w] = gradients[((h ^ (h >> 8)) & 255) as usize];
                    ((x - f64::from(a)) * u + (y - f64::from(b)) * v + (z - f64::from(c)) * w)
                        * 2.12
                };
                lerp(vertex(0), vertex(1), tx)
            };
            lerp(row(0), row(1), ty)
        };
        let value = if tz == 1. {
            plane(1)
        } else {
            lerp(plane(0), plane(1), tz)
        };
        let ridge = 1. - value.abs();
        let contribution = ridge * ridge * ridge_weight;
        height += contribution * amplitude;
        ridge_weight = (2. * contribution).clamp(0., 1.);
        amplitude *= persistence;
        point = point.map(|u| u * 2.);
    }
    (height * 1.25 - 1.) as f32
}
