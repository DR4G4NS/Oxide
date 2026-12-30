//! Native WeatherState 14. The revision belongs to a saved entity body
//! only. The unversioned suffix is also the full writeSync body.
use super::super::{
    codec::{Reads, Writes},
    world::DynamicWorld,
};
use crate::state::strategy::sync::Member;
use crate::state::weather::{WeatherEntry, WeatherState};
use std::{
    io::{Cursor, Error, ErrorKind, Result},
    sync::atomic::Ordering,
};

pub(crate) const CLASS_ID: u8 = 14;

pub(crate) fn write_sync(buf: &mut Vec<u8>, entry: &WeatherEntry) -> Result<()> {
    if !entry.valid() {
        return Err(invalid());
    }
    buf.write_f(entry.effect_time)?;
    buf.write_f(entry.intensity)?;
    buf.write_f(entry.remaining)?;
    buf.write_f(entry.opacity)?;
    buf.write_s(entry.weather_id)?;
    buf.write_f(entry.wind.0)?;
    buf.write_f(entry.wind.1)?;
    buf.write_f(entry.position.0)?;
    buf.write_f(entry.position.1)
}

pub(crate) fn write_chunk(out: &mut Vec<u8>, entry: &WeatherEntry) -> Result<()> {
    let mut row = Vec::with_capacity(41);
    row.write_b(CLASS_ID)?;
    row.write_i(entry.entity_id)?;
    row.write_s(2)?;
    write_sync(&mut row, entry)?;
    out.write_i(row.len() as i32)?;
    out.extend_from_slice(&row);
    Ok(())
}

fn invalid() -> Error {
    Error::new(ErrorKind::InvalidData, "invalid weather entity")
}

pub(crate) fn restore_entity(w: &DynamicWorld, id: i32, body: &[u8]) -> Result<()> {
    let mut input = Cursor::new(body);
    let revision = input.read_s()?;
    if !(0..=2).contains(&revision) {
        return Err(invalid());
    }
    let mut entry = WeatherEntry {
        entity_id: id,
        effect_time: if revision >= 1 { input.read_f()? } else { 0. },
        intensity: input.read_f()?,
        remaining: input.read_f()?,
        opacity: input.read_f()?,
        weather_id: input.read_s()?,
        wind: if revision >= 2 {
            (input.read_f()?, input.read_f()?)
        } else {
            (0., 0.)
        },
        position: (input.read_f()?, input.read_f()?),
    };
    if input.position() != body.len() as u64 || !entry.valid() {
        return Err(invalid());
    }
    let mut state = w.game_state.extras.weather.write();
    if state.entries.len() >= crate::game::weather::LIMIT
        || state.entries.iter().any(|e| e.entity_id == id)
    {
        return Err(invalid());
    }
    if revision < 2 {
        entry.wind = state.direction(&mut w.game_state.extras.destruction.lock().rand);
    }
    w.strategy.synced.add(Member::Weather(id));
    state.entries.push(entry);
    Ok(())
}

pub(crate) fn restore_checkpoint(w: &DynamicWorld, saved: Option<WeatherState>) {
    let mut state = w.game_state.extras.weather.write();
    for entry in &state.entries {
        w.strategy.synced.remove(Member::Weather(entry.entity_id));
    }
    if let Some(saved) = saved {
        for entry in &saved.entries {
            w.strategy.synced.add(Member::Weather(entry.entity_id));
            w.next_enemy_id
                .fetch_max(entry.entity_id + 1, Ordering::Relaxed);
        }
        *state = saved;
    } else {
        state.entries.clear();
        state.free = 0;
        state.queued = 0;
    }
}
