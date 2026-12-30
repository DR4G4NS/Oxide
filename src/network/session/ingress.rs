//! Server-side endpoint and join-phase checks, before generated RPC dispatch.
use crate::network::codec::{read_packet, FRAMEWORK_MESSAGE_ID};
use crate::network::protocol::*;
use std::io::{self, Error, ErrorKind};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Ingress {
    ServerOnly,
    AfterConfirmation,
    High,
    Unregistered,
}

fn packet_ingress(id: u8) -> Ingress {
    match id {
        CONNECT_PACKET_ID
        | CLIENT_SNAPSHOT_PACKET_ID
        | CONNECT_CONFIRM_PACKET_ID
        | PING_PACKET_ID
        | REQUEST_ASSETS_PACKET_ID
        | REQUEST_WORLD_PACKET_ID => Ingress::High,
        ADMIN_REQUEST_PACKET_ID
        | BUILDING_CONTROL_SELECT_PACKET_ID
        | CLIENT_LOGIC_DATA_RELIABLE_PACKET_ID
        | CLIENT_LOGIC_DATA_UNRELIABLE_PACKET_ID
        | CLIENT_PLAN_SNAPSHOT_PACKET_ID
        | COMMAND_BUILDING_PACKET_ID
        | COMMAND_UNITS_PACKET_ID
        | DELETE_PLANS_PACKET_ID
        | DROP_ITEM_PACKET_ID
        | MENU_BUILDER_CHOOSE_PACKET_ID
        | MENU_CHOOSE_PACKET_ID
        | PING_LOCATION_PACKET_ID
        | REQUEST_BLOCK_SNAPSHOT_PACKET_ID
        | REQUEST_BUILD_PAYLOAD_PACKET_ID
        | REQUEST_DEBUG_STATUS_PACKET_ID
        | REQUEST_DROP_PAYLOAD_PACKET_ID
        | REQUEST_ITEM_PACKET_ID
        | REQUEST_UNIT_PAYLOAD_PACKET_ID
        | ROTATE_BLOCK_PACKET_ID
        | SEND_CHAT_PACKET_ID
        | SERVER_BINARY_PACKET_RELIABLE_PACKET_ID
        | SERVER_BINARY_PACKET_UNRELIABLE_PACKET_ID
        | SERVER_PACKET_RELIABLE_PACKET_ID
        | SERVER_PACKET_UNRELIABLE_PACKET_ID
        | SET_PLAYER_TEAM_EDITOR_PACKET_ID
        | SET_UNIT_COMMAND_PACKET_ID
        | SET_UNIT_STANCE_PACKET_ID
        | TEXT_INPUT_RESULT_PACKET_ID
        | TILE_CONFIG_PACKET_ID
        | TILE_TAP_PACKET_ID
        | TRANSFER_INVENTORY_PACKET_ID
        | UNIT_CLEAR_PACKET_ID
        | UNIT_CONTROL_PACKET_ID => Ingress::AfterConfirmation,
        0..=WORLD_DATA_BEGIN_PACKET_ID => Ingress::ServerOnly,
        _ => Ingress::Unregistered,
    }
}

/// ArcNet validates the receiving endpoint before inflating the body. A
/// malformed datagram does not terminate an otherwise valid TCP connection.
pub(super) fn unpack(
    frame: &[u8],
    datagram: bool,
    allow_unknown: impl FnOnce(u8) -> bool,
) -> io::Result<Option<Vec<u8>>> {
    let invalid = |why| Err(Error::new(ErrorKind::InvalidData, why));
    let decoded = match frame {
        [id, body @ ..] if *id as i8 == FRAMEWORK_MESSAGE_ID => match body {
            [0, _, _, _, _, _] | [1 | 2] | [REGISTER_UDP | REGISTER_TCP, _, _, _, _] => {
                read_packet(frame)
            }
            _ => invalid("invalid ArcNet framework message"),
        },
        [id, ..] => match packet_ingress(*id) {
            Ingress::ServerOnly => invalid("server-only packet from a client"),
            Ingress::Unregistered if !allow_unknown(*id) => invalid("unregistered packet ID"),
            _ => read_packet(frame),
        },
        [] => read_packet(frame),
    };
    match decoded {
        Ok(packet) => Ok(Some(packet)),
        Err(_) if datagram => Ok(None),
        Err(err) => Err(err),
    }
}

pub(super) fn may_dispatch_packet(id: u8, confirmed: bool) -> bool {
    match packet_ingress(id) {
        Ingress::ServerOnly => false,
        Ingress::AfterConfirmation => confirmed,
        // Only a relaxed endpoint can reach this branch with an unknown ID.
        Ingress::High | Ingress::Unregistered => true,
    }
}

/// A confirmed connection keeps answering diagnostics across world streams.
/// Snapshot dispatch treats replacement worlds as cameras until confirmation.
/// A direct /sync keeps the live body, subject to the usual input checks.
pub(super) fn during_transfer(id: u8) -> bool {
    matches!(
        id,
        CONNECT_CONFIRM_PACKET_ID
            | CLIENT_SNAPSHOT_PACKET_ID
            | PING_PACKET_ID
            | REQUEST_DEBUG_STATUS_PACKET_ID
    )
}

#[cfg(test)]
mod tests;
