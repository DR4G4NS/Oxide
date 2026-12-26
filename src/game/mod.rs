pub mod block_names;
pub mod bullet_catalog;
pub mod content;
pub mod status;
pub mod unit_types;

/// Arc Position.within compares squared distances and excludes the boundary.
pub(crate) fn within(x: f32, y: f32, tx: f32, ty: f32, range: f32) -> bool {
    let dx = x - tx;
    let dy = y - ty;
    dx * dx + dy * dy < range * range
}

/// Arc's 14-bit sine lookup uses bin midpoints, except on the four
/// cardinal axes. Generate it once so movement and projectile code agree.
pub(crate) fn arc_sin(radians: f32) -> f32 {
    const COUNT: usize = 1 << 14;
    static TABLE: std::sync::OnceLock<Box<[f32]>> = std::sync::OnceLock::new();
    let values = TABLE.get_or_init(|| {
        let mut samples: Box<[f32]> = (0..COUNT)
            .map(|i| {
                let a = (i as f32 + 0.5) / COUNT as f32 * std::f32::consts::TAU;
                f64::from(a).sin() as f32
            })
            .collect();
        for (i, v) in [0.0, 1.0, 0.0, -1.0].into_iter().enumerate() {
            samples[i * COUNT / 4] = v;
        }
        samples
    });
    let index = (radians * (COUNT as f32 / std::f32::consts::TAU)) as i32;
    values[index as usize & (COUNT - 1)]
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
