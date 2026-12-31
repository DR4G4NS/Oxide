//! NetServer announces a confirmed connection once. Rejoining a world on
//! the same socket keeps that connection, including its welcome history.
use crate::network::{
    outbound::FrameEmit,
    protocol::{connection_for_player, SEND_MESSAGE_PACKET_ID},
    units::respawn::joining,
    wire::{
        encode::player_message_frame, encode_player_disconnect_frames, encode_typeio_string,
        frame_generated_packet,
    },
    world::DynamicWorld,
};
use crate::state::administration::Administration;
use std::sync::atomic::Ordering;

pub(super) fn announce(
    out: &dyn FrameEmit,
    admin: &Administration,
    player: i32,
    name: &str,
    joined: bool,
) {
    let options = admin.hosting();
    if options.show_connect_messages {
        let event = if joined { "connected" } else { "disconnected" };
        let text = format!("[accent]{name}[accent] has {event}.");
        if let Ok(frame) = encode_typeio_string(&text)
            .and_then(|s| frame_generated_packet(SEND_MESSAGE_PACKET_ID, &s, false))
        {
            out.broadcast(frame);
        }
    }
    if joined && !options.motd.eq_ignore_ascii_case("off") {
        if let Ok(frame) = player_message_frame(&options.motd, None, None) {
            out.enqueue_to(connection_for_player(player), frame, false);
        }
    }
}

/// A socket can finish after its replacement has already joined. Only the
/// task that removed the matching session may release control or notify peers.
pub(crate) fn release_player(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    admin: &Administration,
    player_id: i32,
    unit_id: i32,
) {
    let session = world
        .player_sessions
        .remove_if(&unit_id, |_, player| player.id == player_id);
    let confirmed = session.is_some();
    if let Some((_, mut session)) = session {
        crate::network::wire::snapshots::retire(world);
        crate::network::units::formation::disconnected(world, session.id);
        announce(out, admin, session.id, &session.name, false);
        if let Ok(frames) = encode_player_disconnect_frames(&session, world) {
            for frame in frames {
                out.broadcast(frame);
            }
        }
        admin.unregister_session(&session.uuid, player_id);
        crate::network::units::release_player_control(world, &mut session);
    }
    // A client can disconnect during the world stream, before ConnectConfirm.
    joining::cancel_stream(world, player_id, unit_id);
    if let Some((_, profile)) = world
        .players
        .remove_if(&unit_id, |_, player| player.player_id == player_id)
    {
        if !profile.dead && !world.enemies.contains_key(&unit_id) {
            world.release_unit_slot(unit_id);
        }
        crate::network::combat::mounts::release_pilot(world, unit_id);
        world.persistence_dirty.store(true, Ordering::Relaxed);
    }
    // A living core ship leaves Groups.sync before its controller.
    if confirmed {
        crate::network::simulation::teams::assignment::disconnected(world, player_id);
    }
}

#[cfg(test)]
mod tests;
