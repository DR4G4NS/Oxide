//! Simplex lattice shared by terrain, logic operations and abilities.
const GRAD3: [[i32; 3]; 12] = [
    [1, 1, 0],
    [-1, 1, 0],
    [1, -1, 0],
    [-1, -1, 0],
    [1, 0, 1],
    [-1, 0, 1],
    [1, 0, -1],
    [-1, 0, -1],
    [0, 1, 1],
    [0, -1, 1],
    [0, 1, -1],
    [0, -1, -1],
];

/// Arc `Simplex.raw2d(seed, x, y)` (audit M22).
pub(crate) fn simplex_raw2d_seeded(seed: i32, x: f64, y: f64) -> f64 {
    const F2: f64 = 0.5 * (1.7320508075688772 - 1.0);
    const G2: f64 = (3.0 - 1.7320508075688772) / 6.0;
    let s = (x + y) * F2;
    let i = simplex_fastfloor(x + s);
    let j = simplex_fastfloor(y + s);
    let t = i.wrapping_add(j) as f64 * G2;
    let x0 = x - (i as f64 - t);
    let y0 = y - (j as f64 - t);
    let (i1, j1) = if x0 > y0 { (1, 0) } else { (0, 1) };
    let x1 = x0 - i1 as f64 + G2;
    let y1 = y0 - j1 as f64 + G2;
    let x2 = x0 - 1.0 + 2.0 * G2;
    let y2 = y0 - 1.0 + 2.0 * G2;
    let ii = i & 255;
    let jj = j & 255;
    let gi0 = (simplex_perm(seed, ii + simplex_perm(seed, jj)) % 12) as usize;
    let gi1 = (simplex_perm(seed, ii + i1 + simplex_perm(seed, jj + j1)) % 12) as usize;
    let gi2 = (simplex_perm(seed, ii + 1 + simplex_perm(seed, jj + 1)) % 12) as usize;
    let n0 = simplex_corner(GRAD3[gi0], x0, y0);
    let n1 = simplex_corner(GRAD3[gi1], x1, y1);
    let n2 = simplex_corner(GRAD3[gi2], x2, y2);
    70.0 * (n0 + n1 + n2)
}

fn simplex_corner(g: [i32; 3], x: f64, y: f64) -> f64 {
    let mut t = 0.5 - x * x - y * y;
    if t < 0.0 {
        0.0
    } else {
        t *= t;
        t * t * (f64::from(g[0]) * x + f64::from(g[1]) * y)
    }
}

fn simplex_perm(seed: i32, x: i32) -> i32 {
    let mut x = (x & 255).wrapping_mul(0x45d9f3b);
    x = (simplex_ushr(x, 16) ^ x).wrapping_mul(0x45d9f3bi32.wrapping_add(seed));
    x = simplex_ushr(x, 16) ^ x;
    x & 0xff
}

fn simplex_ushr(x: i32, n: u32) -> i32 {
    ((x as u32) >> n) as i32
}

fn simplex_fastfloor(x: f64) -> i32 {
    if x > 0.0 {
        x as i32
    } else {
        (x as i32).wrapping_sub(1)
    }
}

/// A tetrahedron gives four contributing gradients. Ranking the three
/// offsets selects one of the six tetrahedra in a skewed lattice cell.
/// Ties favour the x axis, then y.
pub(crate) fn raw3(seed: i32, p: [f64; 3]) -> f64 {
    let skew = (p[0] + p[1] + p[2]) * (1. / 3.);
    let cell = p.map(|x| simplex_fastfloor(x + skew));
    let origin_shift = f64::from(cell[0].wrapping_add(cell[1]).wrapping_add(cell[2])) * (1. / 6.);
    let local: [f64; 3] = std::array::from_fn(|a| p[a] - (f64::from(cell[a]) - origin_shift));
    let [x, y, z] = local;
    let order = [
        u8::from(x < y) + u8::from(x < z),
        u8::from(y <= x) + u8::from(y < z),
        u8::from(z <= x) + u8::from(z <= y),
    ];
    let mut sum = 0.;
    for corner in 0..4u8 {
        let d = order.map(|rank| i32::from(rank < corner));
        let offset = f64::from(corner) * (1. / 6.);
        let [x, y, z]: [f64; 3] = std::array::from_fn(|a| local[a] - f64::from(d[a]) + offset);
        let radius = 0.6 - x * x - y * y - z * z;
        if radius > 0. {
            let mut gradient = 0;
            for axis in (0..3).rev() {
                gradient = simplex_perm(seed, (cell[axis] & 255) + d[axis] + gradient);
            }
            let [i, j, k] = GRAD3[gradient as usize % 12];
            let weight = radius * radius;
            sum += weight * weight * (f64::from(i) * x + f64::from(j) * y + f64::from(k) * z);
        }
    }
    32. * sum
}

pub(crate) fn sample3(
    seed: i32,
    octaves: u32,
    falloff: f64,
    scale: f64,
    position: [f32; 3],
) -> f32 {
    let point = position.map(f64::from);
    let mut magnitude = 1.;
    let mut total = 0.;
    let mut normalization = 0.;
    let mut frequency = scale;
    for _ in 0..octaves {
        let value = raw3(seed, point.map(|v| v * frequency));
        total += (value + 1.) * 0.5 * magnitude;
        normalization += magnitude;
        magnitude *= falloff;
        frequency *= 2.;
    }
    (total / normalization) as f32
}

pub(crate) fn sample2(seed: i32, octaves: u32, falloff: f32, scale: f32, x: f64, y: f64) -> f32 {
    let mut frequency = f64::from(scale);
    let mut weight = 1.;
    let mut sum = 0.;
    let mut total = 0.;
    for _ in 0..octaves {
        let n = simplex_raw2d_seeded(seed, frequency * x, frequency * y);
        sum += (1. + n) * 0.5 * weight;
        total += weight;
        weight *= f64::from(falloff);
        frequency *= 2.;
    }
    (sum / total) as f32
}
