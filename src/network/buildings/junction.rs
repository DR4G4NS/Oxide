//! Each direction advances independently. Only its oldest item may leave
//! during an update, even when several items became ready while blocked.
use super::{
    buffer::{Buffer, Format::Junction as Format},
    data::BuildingData,
    distribution::invalid,
};
use crate::network::{
    economy::{accept_logistics_item_from, offset_position},
    world::{DynamicTile, DynamicWorld},
};
use serde::{Deserialize, Serialize};
use std::io::{Cursor, Result};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Junction {
    lanes: [Buffer; 4],
    #[serde(skip)]
    clock: f32,
    #[serde(skip)]
    last_sample: f32,
}

fn stats() -> &'static crate::game::building::TransportStats {
    crate::game::building::transport(261).expect("junction content")
}

impl Default for Junction {
    fn default() -> Self {
        Self {
            lanes: std::array::from_fn(|_| Buffer::new(stats().buffer)),
            clock: 0.,
            last_sample: 0.,
        }
    }
}

impl Junction {
    pub(crate) fn valid(&self, block: i16) -> bool {
        block == 261 && self.lanes.iter().all(|b| b.valid(Format, stats().buffer))
    }
    fn current(t: &DynamicTile) -> Option<&Self> {
        match t.building_data.as_deref() {
            Some(BuildingData::Junction(state)) => Some(state),
            _ => None,
        }
    }
    fn recover(t: &DynamicTile, now: f32) -> Self {
        let mut state = Self::default();
        for &(d, id, remaining) in &t.junction_items {
            if let Some(lane) = state.lanes.get_mut(usize::from(d)) {
                if crate::game::content::item_stats(id).is_some()
                    && remaining.is_finite()
                    && (0.0..=stats().speed).contains(&remaining)
                {
                    lane.push(Format, id, now - (stats().speed - remaining));
                }
            }
        }
        state
    }
    fn take(t: &mut DynamicTile, now: f32) -> Self {
        match t.building_data.take().map(|data| *data) {
            Some(BuildingData::Junction(state)) => state,
            _ => Self::recover(t, now),
        }
    }
    fn store(self, t: &mut DynamicTile, now: f32) {
        t.junction_items.clear();
        for (d, lane) in self.lanes.iter().enumerate() {
            for (id, start) in lane.iter(Format) {
                let remaining = if now < start {
                    0.
                } else {
                    (stats().speed - (now - start)).max(0.)
                };
                t.junction_items.push((d as u8, id, remaining));
            }
        }
        t.building_data = Some(Box::new(BuildingData::Junction(self)));
    }
    fn update(&mut self, world: &DynamicWorld, t: &DynamicTile, now: f32, delta: f32) {
        // A direct simulation step can advance by delta without advancing
        // the world timer. A distinct sample takes precedence on clock wrap.
        self.clock = if now == self.last_sample {
            self.clock + delta
        } else {
            now
        };
        self.last_sample = now;
        if !t.enabled {
            return;
        }
        let delay = stats().speed / t.modifiers.time_scale;
        for (d, lane) in self.lanes.iter_mut().enumerate() {
            let Some(id) = lane.ready(Format, self.clock, delay) else {
                continue;
            };
            let target = offset_position(t.position, d as u8);
            if super::construction::dynamic_at(world, target).is_some_and(|b| b.team == t.team)
                && accept_logistics_item_from(world, target, id, Some(t.position), 0)
            {
                lane.pop();
            }
        }
    }
}

pub(crate) fn accept(t: &mut DynamicTile, dir: u8, item: i16, now: f32) -> bool {
    if dir >= 4 || crate::game::content::item_stats(item).is_none() {
        return false;
    }
    let mut state = Junction::take(t, now);
    let inserted = state.lanes[usize::from(dir)].push(Format, item, now);
    state.store(t, now);
    inserted
}

pub(crate) fn advance(world: &DynamicWorld, delta: f32) -> bool {
    let mut keys: Vec<_> = world
        .tiles
        .iter()
        .filter(|t| t.block == 261 && !t.junction_items.is_empty())
        .map(|t| t.position)
        .collect();
    keys.sort_unstable();
    let now = *world.game_state.simulation_time.read();
    let mut changed = false;
    for key in keys {
        let Some(mut tile) = world.tiles.get(&key).map(|v| v.clone()) else {
            continue;
        };
        let mut state = Junction::take(&mut tile, now);
        state.update(world, &tile, now, delta);
        let clock = state.clock;
        if let Some(mut live) = world
            .tiles
            .get_mut(&key)
            .filter(|t| t.generation == tile.generation && t.block == 261)
        {
            state.store(&mut live, clock);
            changed = true;
        }
    }
    changed
}

pub(crate) fn write_tail(out: &mut Vec<u8>, t: &DynamicTile, now: f32) -> Result<()> {
    let legacy;
    let state = if let Some(state) = Junction::current(t) {
        state
    } else {
        legacy = Junction::recover(t, now);
        &legacy
    };
    if !state.valid(t.block) {
        return Err(invalid("invalid junction"));
    }
    for lane in &state.lanes {
        lane.write(out)?;
    }
    Ok(())
}

pub(crate) fn read_tail(t: &mut DynamicTile, extra: &[u8], revision: u8) -> Result<()> {
    let mut input = Cursor::new(extra);
    let mut state = Junction::default();
    for lane in &mut state.lanes {
        *lane = Buffer::read(&mut input, Format, stats().buffer, revision == 0)?;
    }
    if input.position() != extra.len() as u64 {
        return Err(invalid("trailing junction data"));
    }
    state.store(t, 0.);
    t.config = vec![0];
    Ok(())
}
