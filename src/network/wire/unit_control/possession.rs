//! TypeIO resolves a unit before the server validates the control request.
//! A null reference relinquishes control, without an immediate core launch.
use super::*;
use crate::network::{decoders::encode_unit_control_forward, units::respawn};
use crate::state::administration::Administration;
use std::io;

pub(crate) struct Transfer {
    pub retire: Option<Vec<u8>>,
    pub forward: Vec<u8>,
}

/// Missing references decode to null. A live, occupied or foreign unit must
/// survive this step so it can be rejected by the ownership checks instead.
fn resolve(w: &DynamicWorld, tag: u8, id: i32) -> (u8, i32) {
    match tag {
        0 => (0, 0),
        1 => control_block(w, id).map_or((0, 0), |(pos, _, _)| (1, pos)),
        2 if !w.enemies.contains_key(&id)
            && crate::network::combat::avatar::body(w, id).is_none() =>
        {
            (0, 0)
        }
        _ => (tag, id),
    }
}

pub(crate) fn request(
    w: &DynamicWorld,
    admin: &Administration,
    player: &mut SessionPlayer,
    tag: u8,
    id: i32,
) -> io::Result<Option<Transfer>> {
    let (tag, id) = resolve(w, tag, id);
    if !unit_control_allowed(w, admin, player, tag, id) {
        return Ok(None);
    }
    let mut retire = None;
    if tag == 0 {
        respawn::release(w, player);
    } else {
        let pilot = !crate::network::economy::player_is_dead(w, player);
        let Some(previous) = apply_unit_control(w, player, tag, id) else {
            return Ok(None);
        };
        if pilot && previous == ControlledUnit::Core {
            retire = Some(encode_unit_despawn_frame(player, previous)?);
        }
    }
    Ok(Some(Transfer {
        retire,
        forward: encode_unit_control_forward(player.id, tag, id)?,
    }))
}

/// LogicAI normally yields to a player. A privileged world processor keeps
/// its unit. Do the tile lookup outside the mutable unit guard.
pub(super) fn protected(w: &DynamicWorld, authority: UnitAuthority) -> bool {
    let UnitAuthority::Logic {
        processor_pos,
        processor_generation,
        ..
    } = authority
    else {
        return false;
    };
    w.tiles
        .get(&processor_pos)
        .is_some_and(|tile| tile.block == 443 && tile.generation == processor_generation)
}
