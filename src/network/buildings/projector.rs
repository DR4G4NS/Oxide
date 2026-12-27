//! Pulse state for MendProjector and OverdriveProjector. Charge and item
//! clocks advance independently. Only the heat values enter the subclass
//! body. Server checkpoints additionally retain the local clocks.
use crate::game::building::{projector, ProjectorStats};
use crate::network::{
    buildings::{data::BuildingData, snapshot::write_power_module},
    codec::{Reads, Writes},
    economy::{inventory_count, inventory_remove, lerp_delta},
    world::DynamicTile,
};
use serde::{Deserialize, Serialize};
use std::io::{Cursor, Error, ErrorKind, Result};

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct Projector {
    pub heat: f32,
    pub phase_heat: f32,
    pub charge: Option<f32>,
    pub item_time: f32,
    #[serde(skip)]
    pub consumption: Option<(f32, f32)>,
}

impl Projector {
    pub(crate) fn valid(self, block: i16) -> bool {
        projector(block).is_some()
            && (0.0..=1.0).contains(&self.heat)
            && (0.0..=1.0).contains(&self.phase_heat)
            && self.charge.is_none_or(|v| v.is_finite() && v >= 0.)
            && self.item_time.is_finite()
            && self.item_time >= 0.
    }

    pub(crate) fn of(t: &DynamicTile) -> Self {
        if let Some(BuildingData::Projector(state)) = t.building_data.as_deref() {
            return *state;
        }
        Self {
            heat: t.transport_progress.clamp(0., 1.),
            phase_heat: t.output_liquid_amount.clamp(0., 1.),
            charge: (t.production_progress > 0.).then_some(t.production_progress),
            item_time: t.ammo_units.max(0.),
            consumption: None,
        }
    }

    fn store(self, t: &mut DynamicTile) {
        if let Some(BuildingData::Projector(state)) = t.building_data.as_deref_mut() {
            *state = self;
        } else {
            t.building_data = Some(Box::new(BuildingData::Projector(self)));
            t.production_progress = 0.;
            t.transport_progress = 0.;
            t.output_liquid_amount = 0.;
            t.ammo_units = 0.;
        }
    }
}

pub(crate) fn supplied(tile: &DynamicTile, s: &ProjectorStats) -> bool {
    s.items()
        .all(|item| inventory_count(&tile.inventory, item) > 0)
}

fn efficiency(tile: &DynamicTile, s: &ProjectorStats, power: f32, cheat: bool) -> (f32, f32) {
    if !tile.enabled {
        return (0., 0.);
    }
    if cheat {
        return (1., 1.);
    }
    let has = supplied(tile, s);
    let power = power.clamp(0., 1.);
    (
        if s.has_boost || has { power } else { 0. },
        if has { power } else { 0. },
    )
}

pub(crate) fn initialize(tile: &mut DynamicTile, game: &crate::state::game_state::GameState) {
    let Some(s) = projector(tile.block) else {
        return;
    };
    let mut state = Projector::of(tile);
    if state.charge.is_none() {
        state.charge = Some(game.extras.destruction.lock().rand.next_float() * s.reload);
        state.store(tile);
    }
}

/// A completed pulse returns its phase heat and the power efficiency that
/// applied before the item timer consumed the last booster.
pub(crate) fn update(
    tile: &mut DynamicTile,
    s: &ProjectorStats,
    delta: f32,
    power: f32,
    now: f32,
    cheat: bool,
    suppressed: bool,
) -> Option<(f32, f32)> {
    let mut state = Projector::of(tile);
    tile.power_stored = power.clamp(0., 1.);
    let (eff, optional) = efficiency(tile, s, power, cheat);
    state.consumption = Some((eff, optional));
    let scale = tile.modifiers.time_scale;
    let scaled = delta * scale;
    state.heat = lerp_delta(state.heat, f32::from(eff > 0. && !suppressed), 0.08, delta);
    let charge = state.charge.get_or_insert(0.);
    *charge += state.heat * if s.mender { scaled } else { delta };
    if s.has_boost {
        state.phase_heat = lerp_delta(state.phase_heat, optional, 0.1, delta);
    }
    let pulse = *charge >= s.reload && !suppressed;
    if pulse {
        *charge = 0.;
    }
    let consume = if s.mender {
        if optional > 0. && (now - state.item_time >= s.use_time / scale || now < state.item_time) {
            state.item_time = now;
            !suppressed
        } else {
            false
        }
    } else {
        if eff > 0. {
            state.item_time += scaled;
        }
        if state.item_time >= s.use_time {
            state.item_time %= s.use_time;
            true
        } else {
            false
        }
    };
    if consume {
        for item in s.items() {
            inventory_remove(&mut tile.inventory, item, 1);
        }
    }
    state.store(tile);
    pulse.then_some((state.phase_heat, eff))
}

pub(crate) fn encode(out: &mut Vec<u8>, tile: &DynamicTile, power: f32) -> Result<()> {
    let s = projector(tile.block)
        .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "unknown projector"))?;
    let state = Projector::of(tile);
    let (eff, optional) = state
        .consumption
        .unwrap_or_else(|| efficiency(tile, s, power, false));
    super::base::header(out, tile, 11)?;
    let mut items: Vec<_> = tile
        .inventory
        .iter()
        .copied()
        .filter(|&(item, n)| item >= 0 && n > 0)
        .collect();
    items.sort_unstable_by_key(|v| v.0);
    out.write_s(
        i16::try_from(items.len())
            .map_err(|_| Error::new(ErrorKind::InvalidInput, "projector inventory"))?,
    )?;
    for (item, n) in items {
        out.write_s(item)?;
        out.write_i(n)?;
    }
    write_power_module(out, tile, power)?;
    super::base::finish(out, tile, (eff * 255.) as u8, (optional * 255.) as u8)?;
    out.write_f(state.heat)?;
    out.write_f(state.phase_heat)
}

pub(crate) fn read_tail(tile: &mut DynamicTile, raw: &[u8]) -> Result<()> {
    let mut r = Cursor::new(raw);
    let state = Projector {
        heat: r.read_f()?,
        phase_heat: r.read_f()?,
        ..Default::default()
    };
    if r.position() as usize != raw.len() || !state.valid(tile.block) {
        return Err(Error::new(ErrorKind::InvalidData, "invalid projector heat"));
    }
    state.store(tile);
    Ok(())
}
