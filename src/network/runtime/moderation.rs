//! The operator names a specific player. A ban, in contrast, can apply to
//! several confirmed players through an address or a historical UUID.
use crate::{
    network::{
        outbound::enqueue_outbound,
        packets::KickReason,
        protocol::{connection_for_player, SEND_MESSAGE_PACKET_ID},
        simulation::teams::assignment::ordered_sessions,
        wire::{encode::frame_generated_packet, persistence::encode_typeio_string},
        world::{PendingConnection, SessionPlayer, WorldStore},
    },
    state::administration::Administration,
};
use dashmap::DashMap;
use std::{collections::BTreeMap, net::IpAddr};

enum Target {
    Player(i32),
    Address(IpAddr),
    Banned,
}

fn select(players: &[SessionPlayer], name: &str) -> Option<Target> {
    // NetServer can permit duplicate names. Keep the first exact match
    // in Groups.player order, even if another name differs only by case.
    if let Some(player) = players.iter().find(|p| p.name == name) {
        return Some(Target::Player(player.id));
    }
    // Legacy Oxide commands also accept a UUID, IP or a name with
    // different capitalization.
    if let Some(player) = players.iter().find(|p| p.uuid == name) {
        return Some(Target::Player(player.id));
    }
    if let Ok(ip) = name.parse::<IpAddr>() {
        return Some(Target::Address(ip.to_canonical()));
    }
    players
        .iter()
        .find(|p| crate::engine::arc_text::same_name(&p.name, name))
        .map(|p| Target::Player(p.id))
}

fn announcement(reason: &KickReason, name: &str) -> Option<Vec<u8>> {
    let text = match reason {
        KickReason::Kick => format!("[scarlet]{name}[scarlet] has been kicked by the server."),
        KickReason::Banned => format!("[scarlet]{name} has been banned."),
        _ => return None,
    };
    let payload = encode_typeio_string(&text).ok()?;
    frame_generated_packet(SEND_MESSAGE_PACKET_ID, &payload, false).ok()
}

pub(super) fn kick_sessions(
    store: &WorldStore,
    connections: &DashMap<i32, PendingConnection>,
    admin: &Administration,
    name: &str,
    reason: KickReason,
) -> usize {
    let players = ordered_sessions(&store.load());
    let selected = if reason == KickReason::Banned {
        Target::Banned
    } else if let Some(target) = select(&players, name) {
        target
    } else {
        return 0;
    };
    // Release the socket registry before touching the writer's close
    // signal, registration lease, observer queues or persistent history.
    let peers: BTreeMap<_, _> = connections
        .iter()
        .map(|p| (*p.key(), p.value().clone()))
        .collect();
    let mut matched = 0;
    for player in players {
        let slot = connection_for_player(player.id);
        let Some(peer) = peers.get(&slot) else {
            continue;
        };
        let ip = peer.ip.to_canonical().to_string();
        let selected = match selected {
            Target::Banned => {
                admin.banned_uuids.contains(&player.uuid) || admin.banned_ips.contains(&ip)
            }
            Target::Address(address) => peer.ip.to_canonical() == address,
            Target::Player(id) => id == player.id,
        };
        if !selected {
            continue;
        }
        let notice = announcement(&reason, &player.name);
        let closing = peer.disconnect_after(reason.clone(), || {
            if let Some(frame) = notice {
                let staged = store.registrations.stage_notice(slot, &frame);
                for (&recipient, other) in &peers {
                    if recipient != slot || !staged {
                        enqueue_outbound(other, frame.clone(), false);
                    }
                }
            }
        });
        if closing {
            matched += 1;
            admin.handle_kicked(&player.uuid, &ip, reason.cooldown());
        }
    }
    matched
}
