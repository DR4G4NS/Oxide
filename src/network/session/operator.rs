//! Operator actions arrive on a joined connection. Keep target lookup,
//! permission checks and side effects on the same path for every action.
use super::*;
use crate::network::decoders::AdminRequestParams;

pub(crate) fn admin_request(
    world: &DynamicWorld,
    connections: &DashMap<i32, PendingConnection>,
    admin: &Administration,
    actor: &SessionPlayer,
    payload: &[u8],
) -> std::io::Result<()> {
    let (target_id, action, params) = decode_admin_request(payload)?;
    if !admin.session_admin(actor.id, &actor.uuid) {
        warn!("Denied admin action {action} by {}", actor.name);
        return Ok(());
    }
    let Some(peer) = connections
        .get(&connection_for_player(target_id))
        .map(|c| c.clone())
    else {
        warn!("Admin action {action} on nonexistent player {target_id}");
        return Ok(());
    };
    // The entity map and the connection map must both be released before
    // a broadcast, disk operation or change of ownership.
    let Some(target) = world
        .player_sessions
        .iter()
        .find(|s| s.id == target_id)
        .map(|s| s.clone())
    else {
        warn!("Admin action {action} on unknown session {target_id}");
        return Ok(());
    };
    if target.id != actor.id && admin.session_admin(target.id, &target.uuid) {
        warn!("Admin action {action} on another admin is denied");
        return Ok(());
    }
    match action {
        0 | 1 => {
            let ip = peer.ip.to_string();
            let reason = if action == 1 {
                admin.ban_uuid(&target.uuid);
                admin.ban_ip(&ip);
                KickReason::Banned
            } else {
                KickReason::Kick
            };
            let duration = reason.cooldown();
            if peer.disconnect(reason) {
                admin.handle_kicked(&target.uuid, &ip, duration);
            }
            info!(
                "Admin {} {} player {}",
                actor.name,
                if action == 1 { "banned" } else { "kicked" },
                target.name
            );
        }
        2 => {
            let trace = encode_trace_info_frame(&target, &peer, admin)?;
            if let Some(to) = connections
                .get(&connection_for_player(actor.id))
                .map(|c| c.clone())
            {
                enqueue_outbound(&to, trace, false);
            }
        }
        3 => {
            // NetServer.adminRequest calls Logic.skipWave directly even
            // when paused, waiting for enemies or running without waves.
            let _guard = world.persistence_lock.lock();
            crate::network::combat::enemy::spawn_wave(world, connections);
            info!("Admin {} skipped the wave", actor.name);
        }
        4 => {
            if let AdminRequestParams::Team(team) = params {
                if crate::network::wire::auth::assign_player_team(world, &target, team) {
                    broadcast_player_snapshot(&target, world, connections)?;
                    info!(
                        "Admin {} switched {} to team {}",
                        actor.name, target.name, team
                    );
                }
            }
        }
        _ => unreachable!("action ordinal validated by decoder"),
    }
    Ok(())
}
