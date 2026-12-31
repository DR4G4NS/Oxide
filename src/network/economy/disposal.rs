//! Incinerators consume their inputs immediately. The standard model
//! retains heat even while its power supply is falling. The slag model
//! checks for liquid but its consumption rate is zero.
use crate::{
    game::content::liquid_stats,
    network::{
        buildings::data::BuildingData,
        world::{DynamicTile, DynamicWorld},
    },
};

pub(crate) fn sample(tile: &DynamicTile) -> Option<(f32, f32)> {
    match tile.building_data.as_deref() {
        Some(BuildingData::Incinerator {
            heat, efficiency, ..
        }) => Some((*heat, *efficiency)),
        _ => None,
    }
}

pub(crate) fn dry(t: &DynamicTile) -> bool {
    matches!(
        t.building_data.as_deref(),
        Some(BuildingData::Incinerator { dry: true, .. })
    )
}

pub(super) fn update(world: &DynamicWorld, tile: &DynamicTile, dt: f32, power: f32) -> bool {
    let efficiency = if !tile.enabled {
        0.
    } else if world.wave_rules.read().team_rule(tile.team).cheat {
        1.
    } else if tile.block == 198 {
        power.clamp(0., 1.)
    } else {
        f32::from(super::stored_liquid_amount(tile, 1) > 0. && dt > 0.)
    };
    let old = sample(tile);
    let heat = if tile.block == 198 {
        // The heat ramp follows wall-clock game ticks even under overdrive.
        super::heat::approach(old.map_or(0., |s| s.0), efficiency, dt.max(0.) * 0.04)
    } else {
        0.
    };
    let empty = tile.block == 209 && tile.enabled && efficiency == 0. && dt > 0.;
    if old == Some((heat, efficiency)) && dry(tile) == empty {
        return false;
    }
    if let Some(mut live) = world
        .tiles
        .get_mut(&tile.position)
        .filter(|t| t.identity() == tile.identity())
    {
        live.building_data = Some(Box::new(BuildingData::Incinerator {
            heat,
            efficiency,
            dry: empty,
        }));
        return true;
    }
    false
}

fn hot(t: &DynamicTile) -> bool {
    t.enabled && sample(t).is_some_and(|(heat, _)| heat > 0.5)
}

pub(super) fn offer_item(w: &DynamicWorld, tile: &DynamicTile, send: bool) -> bool {
    let accepts = if tile.block == 198 {
        hot(tile)
    } else {
        sample(tile).is_some_and(|(_, efficiency)| efficiency > 0.)
    };
    if accepts && send {
        // Even headless, the chance of a burn effect consumes one draw.
        w.game_state.extras.destruction.lock().rand.next_float();
    }
    accepts
}

pub(super) fn accepts_liquid(t: &DynamicTile, id: i16) -> bool {
    hot(t) && liquid_stats(id).is_some_and(|s| s.incinerable)
}

pub(super) fn receive(w: &DynamicWorld, amount: f32) -> f32 {
    w.game_state.extras.destruction.lock().rand.next_float();
    amount
}
