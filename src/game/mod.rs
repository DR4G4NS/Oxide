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
