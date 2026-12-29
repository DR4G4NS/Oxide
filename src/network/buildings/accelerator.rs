//! The launch materials stay in the accelerator until departure. Completing
//! the core opens space for a full Nucleus inventory, even without power.
use crate::network::world::{DynamicTile, DynamicWorld};
use std::io::{Error, ErrorKind, Result};

pub(crate) const BLOCK: i16 = 429;
pub(crate) const CORE: i16 = 341;
const DURATION: f32 = 120.;

pub(crate) fn update(world: &DynamicWorld, tile: &DynamicTile, delta: f32, supply: f32) -> bool {
    let efficiency = if !tile.enabled || tile.modifiers.power_ready != Some(true) {
        0.
    } else if world.wave_rules.read().team_rule(tile.team).cheat {
        1.
    } else {
        supply.clamp(0., 1.)
    };
    // The accelerator advances in global ticks. Building timeScale affects
    // grid demand but is not applied a second time to construction.
    let progress = (tile.production_progress + delta * efficiency / DURATION).min(1.);
    if tile.modifiers.base_efficiency == Some(efficiency) && progress == tile.production_progress {
        return false;
    }
    let Some(mut live) = world
        .tiles
        .get_mut(&tile.position)
        .filter(|t| t.identity() == tile.identity())
    else {
        return false;
    };
    live.modifiers.base_efficiency = Some(efficiency);
    live.production_progress = progress;
    true
}

pub(crate) fn read(tile: &mut DynamicTile, tail: &[u8], revision: u8) -> Result<()> {
    let value = match (revision, tail) {
        (0, []) => 0.,
        (1, [a, b, c, d]) => f32::from_be_bytes([*a, *b, *c, *d]),
        _ => {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "invalid accelerator record",
            ))
        }
    };
    if !(0. ..=1.).contains(&value) {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "invalid accelerator progress",
        ));
    }
    tile.production_progress = value;
    Ok(())
}
