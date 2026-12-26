//! The block's anchor lies at the center, biased toward the lower corner
//! on even footprints. Floor changes made by logic also affect production.
use crate::{
    game::{
        content::{block_navigation, block_stats},
        environment::environment,
    },
    network::{
        combat::floor_at_tile,
        world::{DynamicTile, DynamicWorld},
    },
};
pub(super) fn floors(w: &DynamicWorld, t: &DynamicTile, mut each: impl FnMut(i16)) {
    let size = i32::from(block_stats(t.block).size);
    let offset = -(size - 1) / 2;
    let x = (t.position >> 16) + offset;
    let y = i32::from(t.position as i16) + offset;
    for dx in 0..size {
        for dy in 0..size {
            if (0..w.width).contains(&(x + dx)) && (0..w.height).contains(&(y + dy)) {
                each(floor_at_tile(w, x + dx, y + dy));
            }
        }
    }
}

pub(super) fn sum(w: &DynamicWorld, t: &DynamicTile, attr: i8) -> f32 {
    let spec = block_stats(t.block);
    let mut sum = 0.;
    floors(w, t, |floor| {
        if spec.floating || spec.placeable_liquid || !block_navigation(floor).deep {
            sum += environment(floor).value(attr);
        }
    });
    sum
}

pub(super) fn ambient(w: &DynamicWorld, attr: i8) -> f32 {
    let Some(name) =
        ["heat", "spores", "water", "oil", "light", "sand", "steam"].get(attr as usize)
    else {
        return 0.;
    };
    let base = w.wave_rules.read().attribute(name);
    w.game_state
        .extras
        .weather
        .read()
        .iter()
        .filter(|entry| entry.remaining > 0.)
        .fold(base, |v, state| {
            let amount = match (state.weather_id, attr) {
                (1, 2) => 0.2,
                (2, 2) => -0.1,
                (4, 2) => 0.05,
                (3, 1) => 1.,
                (0 | 3, 4) => -0.15,
                (1, 4) => -0.2,
                (2, 4) => -0.1,
                (4, 4) => -0.3,
                _ => 0.,
            };
            v + amount * state.intensity
        })
}
