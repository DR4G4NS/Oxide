pub mod abilities;
pub(crate) mod astar;
pub mod block_names;
pub mod building;
pub mod bullet_catalog;
pub(crate) mod campaign;
pub mod content;
pub mod drilling;
pub mod environment;
pub(crate) mod fog;
pub(crate) mod logic_blocks;
pub mod mounts;
pub mod production;
pub mod reactor;
pub(crate) mod resources;
pub mod status;
pub mod turrets;
pub mod unit_types;
pub(crate) mod weather;

/// Arc Position.within compares squared distances and excludes the boundary.
pub(crate) fn within(x: f32, y: f32, tx: f32, ty: f32, range: f32) -> bool {
    let dx = x - tx;
    let dy = y - ty;
    dx * dx + dy * dy < range * range
}

/// Arc's 14-bit sine lookup uses bin midpoints, except on the four
/// cardinal axes. Generate it once so movement and projectile code agree.
const ARC_SINE_COUNT: usize = 1 << 14;
fn sin_lookup(index: i32) -> f32 {
    static TABLE: std::sync::OnceLock<Box<[f32]>> = std::sync::OnceLock::new();
    let values = TABLE.get_or_init(|| {
        let mut samples: Box<[f32]> = (0..ARC_SINE_COUNT)
            .map(|i| {
                let a = (i as f32 + 0.5) / ARC_SINE_COUNT as f32 * std::f32::consts::TAU;
                f64::from(a).sin() as f32
            })
            .collect();
        for (i, v) in [0.0, 1.0, 0.0, -1.0].into_iter().enumerate() {
            samples[i * ARC_SINE_COUNT / 4] = v;
        }
        samples
    });
    values[index as usize & (ARC_SINE_COUNT - 1)]
}

pub(crate) fn arc_sin(radians: f32) -> f32 {
    sin_lookup((radians * (ARC_SINE_COUNT as f32 / std::f32::consts::TAU)) as i32)
}

/// Angles.trnsx/y(angle, length) indexes the table directly in degrees.
/// Rounding after a radian conversion can land in the adjacent bin.
pub(crate) fn offset_degrees(angle: f32, length: f32) -> (f32, f32) {
    const SCALE: f32 = ARC_SINE_COUNT as f32 / 360.0;
    (
        sin_lookup(((angle + 90.0) * SCALE) as i32) * length,
        sin_lookup((angle * SCALE) as i32) * length,
    )
}

pub(crate) fn arc_cos(radians: f32) -> f32 {
    arc_sin(radians + std::f32::consts::FRAC_PI_2)
}

/// Direction in degrees using the same odd polynomial and single precision
/// slope as Arc. The small bias on cardinal axes can change a sine table bin.
pub(crate) fn arc_angle(x: f32, y: f32) -> f32 {
    let slope = y / x;
    if !slope.is_finite() {
        return if y > 0.0 {
            90.0
        } else if y < 0.0 {
            270.0
        } else {
            0.0
        };
    }
    let magnitude = f64::from(slope.abs());
    let z = (magnitude - 1.0) / (magnitude + 1.0);
    let mut power = z;
    let mut series = 0.0;
    for factor in [
        0.99997726,
        -0.33262347,
        0.19354346,
        -0.11643287,
        0.05265332,
        -0.0117212,
    ] {
        series += power * factor;
        power *= z * z;
    }
    let angle = (std::f64::consts::FRAC_PI_4 + series).copysign(f64::from(slope)) as f32;
    let angle = if x >= 0.0 {
        angle
    } else if y >= 0.0 {
        angle + std::f32::consts::PI
    } else {
        angle - std::f32::consts::PI
    };
    let degrees = angle * (180.0 / std::f32::consts::PI);
    if degrees < 0.0 {
        degrees + 360.0
    } else {
        degrees
    }
}

fn normalize(angle: f32) -> f32 {
    (angle % 360.0 + 360.0) % 360.0
}

pub(crate) fn angle_distance(from: f32, to: f32) -> f32 {
    let (a, b) = (normalize(from), normalize(to));
    let d = (a - b).abs();
    d.min(360.0 - d)
}

pub(crate) fn turn(from: f32, to: f32, step: f32) -> f32 {
    if angle_distance(from, to) < step {
        return to;
    }
    let (a, b) = (normalize(from), normalize(to));
    if (a > b) == ((a - b).abs() < 180.0) {
        a - step
    } else {
        a + step
    }
}

/// Arc uses a half-open ray crossing test for regular polygon shields.
pub(crate) fn inside_regular_polygon(
    origin: (f32, f32),
    radius: f32,
    sides: u8,
    angle: f32,
    (x, y): (f32, f32),
) -> bool {
    if sides < 3 || radius <= 0. {
        return false;
    }
    let vertex = |i: u8| {
        let a = (f32::from(i) * 360. / f32::from(sides) + angle).to_radians();
        (
            origin.0 + radius * arc_cos(a),
            origin.1 + radius * arc_sin(a),
        )
    };
    // Half-open horizontal ray. The vertex convention matters at the seam.
    let mut prior = vertex(sides - 1);
    let mut inside = false;
    for i in 0..sides {
        let v = vertex(i);
        if (v.1 < y) != (prior.1 < y) && v.0 + (y - v.1) / (prior.1 - v.1) * (prior.0 - v.0) < x {
            inside = !inside;
        }
        prior = v;
    }
    inside
}
