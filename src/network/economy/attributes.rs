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

const NAMES: [&str; 7] = ["heat", "spores", "water", "oil", "light", "sand", "steam"];

fn add_weather(base: f32, attr: usize, entries: &[crate::state::weather::WeatherEntry]) -> f32 {
    entries.iter().fold(base, |v, state| {
        let amount =
            crate::game::weather::get(state.weather_id).map_or(0., |spec| spec.attrs[attr]);
        v + amount * state.opacity
    })
}

pub(crate) fn sample_environment(w: &DynamicWorld) {
    let mut values = {
        let rules = w.wave_rules.read();
        NAMES.map(|name| rules.attribute(name))
    };
    {
        let front = w.game_state.extras.weather.read();
        if !front.entries.is_empty() {
            for (index, value) in values.iter_mut().enumerate() {
                *value = add_weather(*value, index, &front.entries);
            }
        }
    }
    *w.strategy.frame_environment.lock() = Some(values);
}

pub(super) fn ambient(w: &DynamicWorld, attr: i8) -> f32 {
    let index = attr as usize;
    let Some(name) = NAMES.get(index) else {
        return 0.;
    };
    if let Some(values) = *w.strategy.frame_environment.lock() {
        return values[index];
    }
    // Outside a live tick, tools and reconstruction sample current values.
    let base = w.wave_rules.read().attribute(name);
    add_weather(base, index, &w.game_state.extras.weather.read().entries)
}
