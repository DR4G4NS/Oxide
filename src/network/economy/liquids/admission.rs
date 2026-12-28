//! Junctions ask the next inlet before forwarding. A rejected line ends
//! at the junction, so the liquids behind it cannot react with the sender.
use super::{aligned_direction, conveyor_facing_edge, dynamic_at, edge_direction};
use crate::{
    game::content::{block_stats, liquid_stats},
    network::{
        buildings::{bridge, duct, turret},
        economy::disposal,
        world::{DynamicTile, DynamicWorld},
    },
};

fn conduit(w: &DynamicWorld, to: &DynamicTile, source: Option<i32>) -> bool {
    // Accepting a probe wakes a sleeping conduit, even on rejection.
    w.game_state
        .extras
        .buildings
        .lock()
        .wake(to.position, to.generation);
    let Some(pos) = source.filter(|&p| p != to.position) else {
        return true;
    };
    let Some(from) = dynamic_at(w, pos).filter(|t| t.team == to.team) else {
        return false;
    };
    let travel = edge_direction(&from, to.position).or_else(|| aligned_direction(pos, to.position));
    if travel == Some(to.rotation.wrapping_add(2) % 4) {
        return false;
    }
    // Armored inlets restrict local side feeds. A producer separated
    // from this inlet by junctions is no longer an adjacent building.
    !matches!(to.block, 288 | 296)
        || matches!(from.block, 286..=288 | 292 | 296..=298)
        || travel == Some(to.rotation)
        || conveyor_facing_edge(&from, to.position).is_none()
}

/// Check the building's filter and orientation without committing a
/// transfer. Pressure, not this test, bounds the offered volume.
pub(super) fn accepts(w: &DynamicWorld, to: &DynamicTile, source: Option<i32>, id: i16) -> bool {
    let stats = block_stats(to.block);
    if !stats.has_liquids || liquid_stats(id).is_none() {
        return false;
    }
    let compatible = to.stored_liquid == id || to.liquid_amount < 0.2;
    match to.block {
        198 => disposal::accepts_liquid(to, id),
        286..=288 | 296 => conduit(w, to, source) && compatible,
        289..=291 | 299..=301 => compatible,
        292 | 297 | 409 | 414 => false,
        293 | 294 => compatible && to.enabled && source.is_none_or(|p| bridge::accepts(w, to, p)),
        298 => compatible && source.is_some_and(|p| duct::accepts_liquid(w, to, p)),
        408 => {
            compatible
                && !source
                    .and_then(|p| dynamic_at(w, p))
                    .is_some_and(|t| t.block == 409)
        }
        415 => to.enabled,
        _ => match crate::game::turrets::turret(to.block) {
            Some(spec) => turret::accepts_liquid(to, spec, id),
            None => stats.liquid_filter & (1 << id) != 0,
        },
    }
}
