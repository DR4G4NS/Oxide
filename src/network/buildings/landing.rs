//! Landing pads store the selected item independently of an incoming shipment.
use super::{
    config,
    data::BuildingData,
    distribution::{invalid, selection},
};
use crate::{
    game::content::item_stats,
    network::{
        codec::{Reads, Writes},
        world::{DynamicTile, DynamicWorld},
    },
};
use serde::{Deserialize, Serialize};
use std::io::{Cursor, Result};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Landing {
    priority: i32,
    cooldown: f32,
    arriving: i16,
    timer: f32,
    liquid_removed: f32,
}
impl Landing {
    fn idle(priority: i32) -> Self {
        Self {
            priority,
            cooldown: 0.,
            arriving: -1,
            timer: 0.,
            liquid_removed: 0.,
        }
    }

    pub(crate) fn valid(&self) -> bool {
        (self.arriving == -1 || item_stats(self.arriving).is_some())
            && [self.cooldown, self.timer, self.liquid_removed]
                .into_iter()
                .all(f32::is_finite)
    }
}

pub(crate) fn allowed(world: &DynamicWorld, team: u8, raw: &[u8]) -> bool {
    let rules = world.wave_rules.read();
    if !(rules.editor
        || rules.infinite_resources
        || rules.allow_edit_world_processors
        || (team != rules.default_team && !rules.pvp && team != 0))
    {
        return false;
    }
    match config::selected_item(raw) {
        None => false,
        Some(None) => true,
        Some(Some(i)) => item_stats(i).is_some_and(|s| {
            !s.removed
                && match rules.planet.as_str() {
                    "serpulo" => s.serpulo,
                    "erekir" => s.erekir,
                    "sun" => s.sun,
                    _ => s.serpulo && s.erekir,
                }
        }),
    }
}

pub(crate) fn initialize(world: &DynamicWorld, position: i32, raw: &[u8]) {
    let Some((key, team)) = world
        .tiles
        .get(&position)
        .filter(|t| t.block == 428 && t.building_data.is_none())
        .map(|t| (t.identity(), t.team))
    else {
        return;
    };
    let ok = allowed(world, team, raw);
    let priority = world.game_state.extras.destruction.lock().rand.next_long() as i32;
    if let Some(mut t) = world
        .tiles
        .get_mut(&position)
        .filter(|t| t.identity() == key && t.block == 428)
    {
        t.building_data = Some(Box::new(BuildingData::Landing(Landing::idle(priority))));
        if !ok {
            t.config = vec![0];
        }
    }
}

pub(crate) fn read(t: &mut DynamicTile, raw: &[u8], revision: u8) -> Result<()> {
    let mut c = Cursor::new(raw);
    let item = selection(c.read_s()?, config::CONTENT_ITEM)?;
    let mut state = Landing::idle(c.read_i()?);
    state.cooldown = c.read_f()?;
    if revision >= 1 {
        state.arriving = c.read_s()?;
        state.timer = c.read_f()?;
        state.liquid_removed = c.read_f()?;
    }
    if !state.valid() || c.position() != raw.len() as u64 {
        return Err(invalid("invalid landing pad state"));
    }
    t.config = item;
    t.building_data = Some(Box::new(BuildingData::Landing(state)));
    Ok(())
}

pub(crate) fn write(out: &mut Vec<u8>, t: &DynamicTile) -> Result<()> {
    let state = match t.building_data.as_deref() {
        Some(BuildingData::Landing(state)) => state.clone(),
        Some(BuildingData::LandingPriority(priority)) => Landing::idle(*priority),
        _ => Landing::idle(0),
    };
    out.write_s(config::selected_item(&t.config).flatten().unwrap_or(-1))?;
    out.write_i(state.priority)?;
    out.write_f(state.cooldown)?;
    out.write_s(state.arriving)?;
    out.write_f(state.timer)?;
    out.write_f(state.liquid_removed)
}
