//! NetServer announces a confirmed connection once. Rejoining a world on
//! the same socket keeps that connection, including its welcome history.
use super::Administration;
use crate::network::{
    outbound::FrameEmit,
    protocol::{connection_for_player, SEND_MESSAGE_PACKET_ID},
    wire::{encode::player_message_frame, encode_typeio_string, frame_generated_packet},
};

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

#[cfg(test)]
mod tests;
