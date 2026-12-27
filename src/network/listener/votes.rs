//! Map confirmed network identities into the server's vote session.
use super::{
    broadcast, connection_for_player, encode_typeio_string, frame_generated_packet, player_team,
    send_message_to_player, Administration, DashMap, DynamicWorld, KickReason, PendingConnection,
    SessionPlayer, SEND_MESSAGE_PACKET_ID,
};
use crate::state::administration::votes::{Notice, Voter, KICK_DURATION};
use std::time::Instant;

type Connections = DashMap<i32, PendingConnection>;

fn voters(world: &DynamicWorld, connections: &Connections, admin: &Administration) -> Vec<Voter> {
    let sessions: Vec<_> = world
        .player_sessions
        .iter()
        .map(|p| p.value().clone())
        .collect();
    let mut players = Vec::with_capacity(sessions.len());
    for session in sessions {
        let Some(ip) = connections
            .get(&connection_for_player(session.id))
            .map(|c| c.ip)
        else {
            continue;
        };
        players.push(Voter {
            id: session.id,
            team: player_team(world, &session),
            admin: session.admin || admin.connected_admin(&session.uuid),
            ip: ip.to_string(),
            name: session.name,
            uuid: session.uuid,
        });
    }
    players.sort_by_key(|p| p.id);
    players
}

pub(super) fn handle(
    world: &DynamicWorld,
    connections: &Connections,
    admin: &Administration,
    actor: &SessionPlayer,
    start: bool,
    args: &str,
) {
    let mut players = voters(world, connections, admin);
    let Some(current) = players
        .iter_mut()
        .find(|p| p.id == actor.id && p.uuid == actor.uuid)
    else {
        return;
    };
    // The session has just revalidated this connection's device grant.
    current.admin = actor.admin;
    let events = admin.vote_command(Instant::now(), &players, actor.id, start, args);
    deliver(connections, admin, &players, Some(actor.id), events);
}

pub(crate) fn expire_vote(
    world: &DynamicWorld,
    connections: &Connections,
    admin: &Administration,
    now: Instant,
) {
    let players = voters(world, connections, admin);
    let events = admin.expire_vote(now, players.len());
    deliver(connections, admin, &players, None, events);
}

fn deliver(
    connections: &Connections,
    admin: &Administration,
    players: &[Voter],
    actor: Option<i32>,
    events: Vec<Notice>,
) {
    for event in events {
        match event {
            Notice::Reply(message) => {
                if let Some(id) = actor {
                    send_message_to_player(connections, id, &message);
                }
            }
            Notice::Announce(message) => {
                if let Ok(frame) = encode_typeio_string(&message)
                    .and_then(|body| frame_generated_packet(SEND_MESSAGE_PACKET_ID, &body, false))
                {
                    broadcast(connections, frame);
                }
            }
            Notice::Kick(uuid) => {
                for target in players.iter().filter(|p| p.uuid == uuid) {
                    let sent = connections
                        .get(&connection_for_player(target.id))
                        .is_some_and(|c| c.disconnect(KickReason::Vote));
                    if sent {
                        admin.handle_kicked(&uuid, &target.ip, KICK_DURATION);
                    }
                }
            }
        }
    }
}
