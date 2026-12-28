//! Client session/transport layer.
//!
//! Extracted from `listener.rs` (P2 listener split): the per-connection
//! `handle_tcp` task that owns the client session lifecycle (handshake,
//! frame reads, packet dispatch, teardown) plus the TCP frame I/O
//! helpers (`read_frame`, `send_world_stream`).

use crate::network::buildings::construction::apply_build_plans;
use crate::network::buildings::construction::encode_begin_break;
use crate::network::buildings::construction::encode_begin_place;
use crate::network::buildings::construction::remove_team_plan;
use crate::network::codec::{
    read_packet, write_tcp_packet, Reads, FRAMEWORK_MESSAGE_ID, MAX_PACKET_SIZE,
};
use crate::network::economy::compute_power_efficiency;
use crate::network::economy::payload::{
    apply_request_build_payload, apply_request_drop_payload, apply_request_unit_payload,
};
use crate::network::listener::apply_client_snapshot;
use crate::network::listener::apply_rotate_block;
use crate::network::listener::apply_tile_config;
use crate::network::listener::broadcast_player_snapshot;
use crate::network::listener::broadcast_respawn;
use crate::network::listener::deposit_player_inventory;
use crate::network::listener::encode_block_snapshot;
use crate::network::listener::encode_construct_finish;
use crate::network::listener::encode_rotate_block_frame;
use crate::network::listener::encode_take_items_frame;
use crate::network::listener::encode_tile_config_frame;
use crate::network::listener::encode_transfer_item_to_frame;
use crate::network::listener::player_team;
use crate::network::listener::request_block_snapshot_target;
use crate::network::listener::respawn_session_player;
use crate::network::listener::unit_control_allowed;
use crate::network::listener::valid_client_noop_payload;
use crate::network::listener::withdraw_items_to_player;
use crate::network::listener::SnapshotTarget;
use crate::network::listener::*;
use crate::network::outbound::forward_call;
use crate::network::packets::{KickReason, Packet};
use crate::network::protocol::*;
use crate::network::wire::encode::{player_call, request_item_call};
use crate::network::world::{
    DynamicTile, DynamicWorld, PendingBreak, PendingBuild, PendingConnection, Projectile,
    SessionPlayer, StreamMap, WorldStore,
};
use crate::state::administration::{Administration, ClientKey, ClientLogin};
use dashmap::DashMap;
use std::collections::HashSet;
use std::io::{Error, ErrorKind};
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpStream, UdpSocket};
use tracing::{debug, info, warn};

#[cfg(test)]
mod diagnostics;
mod replay;
pub(crate) use replay::replay_active_projectiles;
pub use replay::{
    encode_all_player_snapshots, read_frame, replay_dynamic_tiles, replay_pending_breaks,
    replay_pending_builds, send_all_player_snapshots, send_generated_packet,
    send_generated_packet_prefer_udp, send_player_spawn, send_state_snapshot, send_world_stream,
    world_stream_frames,
};
pub(crate) use replay::{framework_ping, framework_ping_reply, packet_id_label};

use crate::network::buildings::construction::{dynamic_at, effective_building_team, project_world};

/// A socket can finish after its replacement has already joined. Only the
/// task that removed the matching session may release control or notify peers.
pub(crate) fn release_player(
    world: &DynamicWorld,
    connections: &DashMap<i32, PendingConnection>,
    admin: &Administration,
    player_id: i32,
    unit_id: i32,
) {
    if let Some((_, mut session)) = world
        .player_sessions
        .remove_if(&unit_id, |_, player| player.id == player_id)
    {
        crate::network::simulation::teams::assignment::disconnected(world, session.id);
        crate::network::units::formation::disconnected(world, session.id);
        if let Ok(frames) = encode_player_disconnect_frames(&session, world) {
            for frame in frames {
                broadcast(connections, frame);
            }
        }
        admin.unregister_session(&session.uuid, player_id);
        crate::network::buildings::plans::pause_player_build_queue(world, &session);
        if matches!(
            session.controlled_unit,
            crate::network::world::ControlledUnit::Standard(_)
        ) {
            crate::network::units::switch_player_unit(world, &mut session, None);
        }
    }
    // A client can disconnect during the world stream, before ConnectConfirm.
    if world
        .players
        .remove_if(&unit_id, |_, player| player.player_id == player_id)
        .is_some()
    {
        world.game_state.extras.weapons.remove(&unit_id);
        world.persistence_dirty.store(true, Ordering::Relaxed);
    }
}

/// In relaxed mode a returning client may arrive before the old socket times
/// out. The TCP task owns a channel handle, so removing the map entry alone
/// leaves it able to submit commands and confirm the old world.
pub(crate) fn replace_stale_uuid_session(
    world: &DynamicWorld,
    connections: &DashMap<i32, PendingConnection>,
    admin: &Administration,
    uuid: &str,
    incoming_connection_id: i32,
) {
    let mut stale = HashSet::new();
    for session in &world.player_sessions {
        if session.uuid == uuid {
            stale.insert((*session.key(), session.id));
        }
    }
    for player in &world.players {
        if player.uuid == uuid {
            stale.insert((*player.key(), player.player_id));
        }
    }
    for (unit_id, player_id) in stale {
        let old_connection = connection_for_player(player_id);
        if old_connection == incoming_connection_id {
            continue;
        }
        if let Some((_, old)) = connections.remove(&old_connection) {
            old.disconnect(KickReason::IdInUse);
        }
        release_player(world, connections, admin, player_id, unit_id);
    }
}

async fn send_response(
    writer: &mut OwnedWriteHalf,
    socket: &UdpSocket,
    endpoint: Option<SocketAddr>,
    frame: &[u8],
) -> std::io::Result<()> {
    if let (Some(address), Some(body)) =
        (endpoint, crate::network::outbound::unreliable_body(frame))
    {
        if socket.send_to(body, address).await.is_ok() {
            return Ok(());
        }
    }
    writer.write_all(frame).await
}

fn status_flags(disconnected: bool, connected: bool, added: bool, begun: bool) -> i32 {
    i32::from(disconnected)
        | (i32::from(connected) << 1)
        | (i32::from(added) << 2)
        | (i32::from(begun) << 3)
}

#[allow(clippy::too_many_arguments)]
pub async fn handle_tcp(
    socket: TcpStream,
    peer: SocketAddr,
    connection_id: i32,
    admin: Administration,
    mut outbound: tokio::sync::mpsc::Receiver<Vec<u8>>,
    mut udp_inbound: tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>,
    connections: Arc<DashMap<i32, PendingConnection>>,
    store: WorldStore,
    udp_socket: Arc<UdpSocket>,
) -> std::io::Result<()> {
    let opened = std::time::Instant::now();
    socket.set_nodelay(true)?;
    let (mut reader, mut writer) = socket.into_split();
    let mut inbound = replay::FrameReader::default();
    let endpoint = || {
        connections
            .get(&connection_id)
            .and_then(|connection| *connection.udp_endpoint.read())
    };
    writer
        .write_all(&framework_registration(REGISTER_TCP, connection_id))
        .await?;
    let mut joined = false;
    let mut refreshing = false;
    let mut awaiting_confirm = false;
    let mut transferred: Option<Arc<StreamMap>> = None;
    let mut session_player: Option<SessionPlayer> = None;
    let mut login: Option<ClientLogin> = None;
    // P1 anticheat: wall-clock baseline of the last accepted ClientSnapshot
    // (official NetConnection.lastReceivedClientTime).
    let mut last_client_snapshot_time = std::time::Instant::now();
    let mut updates = admin.snapshot_changes();
    let mut snapshot_interval = store.snapshots.schedule(*updates.borrow_and_update());
    // Arc TcpConnection.keepAliveMillis = 8000: if TCP has been quiet that
    // long, send a Framework Ping (the repo's RTT probe; KeepAlive also
    // satisfies the client 12 s read timeout). First tick is delayed so the
    // RegisterTCP write is not immediately followed by a ping.
    let keepalive_start = tokio::time::Instant::now() + crate::network::listener::TCP_KEEPALIVE;
    let mut keepalive_interval =
        tokio::time::interval_at(keepalive_start, crate::network::listener::TCP_KEEPALIVE);
    keepalive_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    // Round 74d develop: framework PING round trip (the 158.1 client's
    // in-game ping is the RTT of ITS pings, which we echo below; ours
    // measures the same trip from the server side). The client answers a
    // non-reply Ping with a reply carrying the same id (Connection.
    // notifyReceived, bytecode 158.1). 0 = not measured yet.
    let mut keepalive_sent_at: Option<(std::time::Instant, i32)> = None;
    let mut next_ping_id: i32 = 1;
    let mut last_tcp_read = std::time::Instant::now();
    let mut last_udp_comm = std::time::Instant::now();
    let mut packet_rate = crate::network::listener::ChatRateLimiter::new();
    let mut deposit_rate = crate::network::listener::ChatRateLimiter::new();
    let connection_state = connections
        .get(&connection_id)
        .map(|connection| connection.value().clone())
        .or_else(|| {
            // Tests construct sessions without the shared registry; the
            // diagnostics degrade gracefully.
            None
        });

    let disconnect = connection_state
        .as_ref()
        .map(|connection| connection.disconnect.clone())
        .unwrap_or_else(|| tokio::sync::watch::Sender::new(None));
    let mut close = disconnect.subscribe();

    let mut last_host_maps = store
        .load()
        .game_state
        .host_map_events
        .load(Ordering::Relaxed);

    loop {
        // Reload the shared world each iteration so `host` hot-swaps and the
        // re-streamed ConnectConfirm apply to the new map immediately.
        let world = store.load();
        let host_maps = world.game_state.host_map_events.load(Ordering::Relaxed);
        if host_maps != last_host_maps {
            last_host_maps = host_maps;
            refreshing = false;
            if !joined && session_player.is_some() {
                let reason = KickReason::Custom(
                    "[scarlet]Server switched maps; reconnect to load the new world.".into(),
                );
                writer.write_all(&kick_reason_frame(&reason)?).await?;
                return Ok(());
            }
            awaiting_confirm = joined;
            transferred = world.strategy.host_map.get().cloned();
            if let Some(player) = session_player.as_mut() {
                if let Some(fresh) = world.player_sessions.iter().find(|p| p.id == player.id) {
                    *player = fresh.clone();
                }
            }
        }
        if let Some(player) = session_player.as_mut() {
            if let Some(profile) = world.player_profiles.get(&player.uuid) {
                if player.unit_id != profile.unit_id {
                    player.unit_id = profile.unit_id;
                    player.x = profile.x;
                    player.y = profile.y;
                    player.shooting = false;
                    player.weapon_aim = None;
                    player.boosting = false;
                }
            }
        }
        // Grants and revocations apply to active sessions, including the
        // player snapshots consumed by everyone else in the same world.
        if let (Some(active), Some(player)) = (login.as_ref(), session_player.as_mut()) {
            let authorized = active.is_admin();
            if player.admin != authorized {
                player.admin = authorized;
                if let Some(mut live) = world.player_sessions.get_mut(&player.unit_id) {
                    if live.id == player.id {
                        live.admin = authorized;
                    }
                }
            }
        }
        let tcp_deadline = tokio::time::Instant::now()
            + crate::network::listener::TCP_TIMEOUT.saturating_sub(last_tcp_read.elapsed());
        let frame = tokio::select! {
            // The writer owns socket closure. Read a pre-existing request as
            // well as new ones and release the watch guard before any await.
            reason = async {
                close.wait_for(Option::is_some).await.ok().and_then(|value|value.clone())
            } => {
                if let Some(reason)=reason {
                    let message=kick_reason_frame(&reason)?;
                    tokio::time::timeout(crate::network::listener::TCP_TIMEOUT,writer.write_all(&message)).await??;
                }
                return Ok(());
            }

            result = inbound.read_next_frame(&mut reader) => {
                last_tcp_read = std::time::Instant::now();
                result.map_err(|err| {
                    if err.kind() == ErrorKind::UnexpectedEof {
                        let phase = if joined {
                            "after joining"
                        } else if session_player.is_some() {
                            "while loading the world"
                        } else {
                            "before ConnectPacket"
                        };
                        Error::new(ErrorKind::UnexpectedEof, format!("{phase}: {err}"))
                    } else {
                        err
                    }
                })?
            }
            message = outbound.recv() => {
                let message = message.ok_or_else(|| {
                    Error::new(ErrorKind::ConnectionAborted, "outbound channel closed")
                })?;
                if let Some(connection) = &connection_state {
                    connection.outbound_queued.fetch_sub(1, Ordering::Relaxed);
                }
                writer.write_all(&message).await?;
                continue;
            }
            message = udp_inbound.recv(), if joined => {
                last_udp_comm = std::time::Instant::now();
                message.ok_or_else(|| {
                    Error::new(ErrorKind::ConnectionAborted, "UDP inbound channel closed")
                })?
            }
            _ = tokio::time::sleep_until(tcp_deadline) => {
                return Err(Error::new(
                    ErrorKind::TimedOut,
                    format!(
                        "ArcNet TCP timeout ({} ms without a TCP read)",
                        crate::network::listener::TCP_TIMEOUT.as_millis()
                    ),
                ));
            }
            _ = keepalive_interval.tick() => {
                // Framework Ping (type 0) instead of the one-way KeepAlive:
                // the client replies, so the server can measure the RTT.
                let ping_id = next_ping_id;
                next_ping_id = next_ping_id.wrapping_add(1);
                keepalive_sent_at = Some((std::time::Instant::now(), ping_id));
                writer.write_all(&framework_ping(ping_id)).await?;
                if let Some(endpoint) = connections
                    .get(&connection_id)
                    .and_then(|connection| *connection.udp_endpoint.read())
                {
                    if udp_needs_keepalive(last_udp_comm, std::time::Instant::now()) {
                        let _ = udp_socket
                            .send_to(&framework_keepalive_udp(), endpoint)
                            .await;
                        last_udp_comm = std::time::Instant::now();
                    }
                }
                continue;
            }
            Ok(()) = updates.changed() => {
                snapshot_interval = store.snapshots.schedule(*updates.borrow_and_update());
                continue;
            }
            due = snapshot_interval.tick(), if joined && !awaiting_confirm => {
                // The selected world can have changed while waiting for a
                // socket event. Never interleave old UDP entity frames with
                // the new world stream.
                if host_maps != world.game_state.host_map_events.load(Ordering::Relaxed) {
                    continue;
                }
                let destination = endpoint();
                let team = session_player.as_ref().map(|p| player_team(&world, p));
                let frames = store.snapshots.for_view(&world, team, due)?;
                for frame in frames.iter() {
                    send_response(&mut writer, &udp_socket, destination, frame).await?;
                }
                continue;
            }
        };
        // A queued packet and a disconnect may become ready together.
        if close.borrow().is_some() {
            continue;
        }
        let received_at = std::time::Instant::now();
        if let Some(connection) = &connection_state {
            connection.last_packet_epoch_ms.store(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|duration| duration.as_millis() as u64)
                    .unwrap_or(0),
                Ordering::Relaxed,
            );
        }
        let packet_data = read_packet(std::io::Cursor::new(frame))?;
        if packet_data.is_empty() || packet_data[0] as i8 == FRAMEWORK_MESSAGE_ID {
            // ArcNet framework message. Payload layout (PacketSerializer.
            // writeFramework, 158.1): [b type][...]. Ping = [b 0][i32 id]
            // [b isReply]; KeepAlive = [b 2] (no answer).
            if let Some((ping_id, is_reply)) = parse_framework_ping(&packet_data) {
                if is_reply {
                    // Answer to OUR ping: measure the server-side RTT.
                    if let (Some(connection), Some((sent, sent_id))) =
                        (&connection_state, keepalive_sent_at.take())
                    {
                        if sent_id == ping_id {
                            connection.last_keepalive_rtt_ms.store(
                                received_at.duration_since(sent).as_millis() as u64,
                                Ordering::Relaxed,
                            );
                        }
                    }
                } else {
                    // The client's ping (it displays this RTT): echo it back
                    // with isReply=true, exactly like Connection.notifyReceived.
                    writer.write_all(&framework_ping_reply(ping_id)).await?;
                }
            }
            continue;
        }
        if !record_inbound_game_packet(
            &mut packet_rate,
            &packet_data,
            admin.limits().packet_spam_limit,
        ) {
            let ip = peer.ip().to_string();
            warn!(
                "Blacklisting IP {} as potential DOS attack - packet spam",
                ip
            );
            admin.blacklist_flood(&ip);
            return Err(Error::new(
                ErrorKind::ConnectionAborted,
                "packet spam limit exceeded",
            ));
        }
        if (joined && awaiting_confirm && packet_data[0] != CONNECT_CONFIRM_PACKET_ID)
            || (session_player.is_some()
                && host_maps != world.game_state.host_map_events.load(Ordering::Acquire))
        {
            // A delayed input from a discarded world must never configure a
            // building at the same coordinates on the replacement map.
            continue;
        }
        if joined {
            if let Some(local) = session_player.as_mut() {
                if let Some(active) = world
                    .player_sessions
                    .iter()
                    .find(|active| active.id == local.id)
                {
                    *local = active.value().clone();
                }
            }
        }

        let id = packet_data[0];
        match Packet::read(std::io::Cursor::new(&packet_data[1..]), id)
            .map_err(|err| Error::new(err.kind(), format!("packet {id}: {err}")))
        {
            Ok(Packet::MissingIdentity) => {
                writer
                    .write_all(&kick_reason_frame(&KickReason::IdInUse)?)
                    .await?;
                return Ok(());
            }
            Ok(Packet::ConnectPacket(mut connect)) => {
                use crate::state::administration::display::{display_name, raw_name, strip_colors};
                // P0-11: the 158.1 client does not send ConnectPacket until
                // RegisterUDP completes. Reject an early ConnectPacket so a
                // session is never promoted from TCP-only.
                if !udp_handshake_complete(&connections, connection_id) {
                    warn!(
                        "Ignoring ConnectPacket from {} (connection {}); UDP is not registered",
                        peer, connection_id
                    );
                    continue;
                }
                if session_player.is_some() || joined || awaiting_confirm {
                    writer
                        .write_all(&kick_reason_frame(&KickReason::IdInUse)?)
                        .await?;
                    return Ok(());
                }
                let ip = peer.ip().to_string();
                connect.name = raw_name(
                    &connect.name,
                    world.game_state.simulation_version
                        == crate::compat_target::SimulationVersion::Current,
                );
                if admin.is_banned(&ip, &connect.uuid)
                    || admin.check_uuid_changes(&ip, &connect.uuid, std::time::Instant::now())
                    || admin.is_name_banned(&connect.name)
                {
                    let reason = KickReason::Banned;
                    admin.kick_address(&ip, reason.cooldown());
                    writer.write_all(&kick_reason_frame(&reason)?).await?;
                    return Ok(());
                }
                // 3. recent kick: `Time.millis() < getKickTime(uuid, ip)`
                //    -> KickReason.recentKick (5) (M4: consulted by
                //    uuid+ip like Administration.getKickTime). Expired
                //    cooldowns are cleared so the maps stay bounded.
                if admin
                    .kick_time(&connect.uuid, &ip)
                    .is_some_and(|until| std::time::Instant::now() < until)
                {
                    if let Ok(frame) = kick_reason_frame(&KickReason::RecentKick) {
                        // recentKick (direct write, round-73 A1)
                        writer.write_all(&frame).await?;
                    }
                    return Ok(());
                }
                admin.clear_kick_time(&connect.uuid, &ip);
                // 4. player limit (admin bypass).
                let current_players = world.player_sessions.len() as u32;
                let client_key = ClientKey::new(&connect.usid);
                if admin.client_at_limit(current_players, &connect.uuid, client_key) {
                    if let Ok(frame) = kick_reason_frame(&KickReason::PlayerLimit) {
                        // playerLimit (direct write, round-73 A1)
                        writer.write_all(&frame).await?;
                    }
                    return Ok(());
                }
                // 5. mods incompatibility: the vanilla server registers no
                //    mods, so any client mod is "Unnecessary" and the
                //    connection is kicked with a formatted message
                //    (`con.kick(result.toString(), 0)` — no cooldown).
                if !connect.mods.is_empty() {
                    let mut result = String::from("[accent]Incompatible mods![]\n\n");
                    result.push_str("Unnecessary mods:[lightgray]\n> ");
                    result.push_str(&connect.mods.join("\n> "));
                    if let Ok(frame) = kick_message_frame(&result) {
                        // incompatible mods (direct write, round-73 A1)
                        writer.write_all(&frame).await?;
                    }
                    warn!(
                        "Kicked {}: {} incompatible mod(s): {}",
                        peer,
                        connect.mods.len(),
                        connect.mods.join(", ")
                    );
                    return Ok(());
                }
                // 6. Whitelist admission is bound to both identity fields.
                if !admin.allowed_client(&connect.uuid, client_key) {
                    if let Ok(frame) = kick_reason_frame(&KickReason::Whitelist) {
                        // whitelist (direct write, round-73 A1)
                        writer.write_all(&frame).await?;
                    }
                    return Ok(());
                }
                // 7. Version type and custom-client policy precede strict duplicate checks.
                const SERVER_BUILD: i32 = crate::compat_target::CURRENT_PROTOCOL_BUILD;
                const SERVER_TYPE: &str = "official";
                let mut kick_reason: Option<KickReason> = None;
                if connect.version_type != SERVER_TYPE {
                    kick_reason = Some(KickReason::TypeMismatch); // typeMismatch
                } else if connect.version == -1 {
                    kick_reason = Some(KickReason::CustomClient); // customClient
                }
                // 8. strict duplicates (official `preventDuplicates =
                //    headless && admins.isStrict()`): duplicate names ->
                //    nameInUse (6), duplicate uuid/usid -> idInUse (7).
                let strict = admin.strict_connections();
                if kick_reason.is_none() && strict {
                    let wanted = strip_colors(&connect.name)
                        .trim_matches(|ch| ch <= ' ')
                        .to_lowercase();
                    if world.player_sessions.iter().any(|session| {
                        strip_colors(&session.name)
                            .trim_matches(|ch| ch <= ' ')
                            .to_lowercase()
                            == wanted
                    }) {
                        kick_reason = Some(KickReason::NameInUse);
                    }
                }
                if kick_reason.is_none() && strict {
                    let duplicate_id = world
                        .player_sessions
                        .iter()
                        .any(|session| session.value().uuid == connect.uuid);
                    if duplicate_id {
                        kick_reason = Some(KickReason::IdInUse); // idInUse
                    }
                }
                if kick_reason.is_none() {
                    connect.name = display_name(&connect.name);
                    if connect.name.trim_matches(|ch| ch <= ' ').is_empty() {
                        kick_reason = Some(KickReason::NameEmpty);
                    } else if connect.version != SERVER_BUILD {
                        kick_reason = Some(if connect.version > SERVER_BUILD {
                            KickReason::ServerOutdated
                        } else {
                            KickReason::ClientOutdated
                        });
                    }
                }
                if let Some(reason) = kick_reason {
                    if let Ok(frame) = kick_reason_frame(&reason) {
                        // version/type/nameEmpty/nameInUse/idInUse
                        // (direct write, round-73 A1)
                        writer.write_all(&frame).await?;
                    }
                    return Ok(());
                }
                let player_id = player_id_for_connection(connection_id);
                let Some(active) = admin.begin_login(player_id, &connect.uuid, client_key) else {
                    writer
                        .write_all(&kick_reason_frame(&KickReason::IdInUse)?)
                        .await?;
                    return Ok(());
                };
                let is_admin_player = active.is_admin();
                login = Some(active);
                info!(
                    "Mindustry client connected: name={}, uuid={}, build={}",
                    connect.name, connect.uuid, connect.version
                );
                if let Some(connection) = connections.get(&connection_id) {
                    *connection.player_name.write() = Some(connect.name.clone());
                }
                admin.player_joined(
                    &connect.uuid,
                    &ip,
                    &connect.name,
                    &connect.locale,
                    connect.mobile,
                    world.game_state.simulation_version,
                );
                let uuid = connect.uuid.clone();
                replace_stale_uuid_session(&world, &connections, &admin, &uuid, connection_id);
                let unit_id = initial_unit_for_connection(connection_id);
                // Official NetServer.assignTeam runs on ConnectPacket (before
                // sendWorldData) so the world stream and core spawn already
                // use the PvP team. ConnectConfirm only finishes the join.
                let persisted_team = world
                    .player_profiles
                    .get(&uuid)
                    .map(|profile| profile.team)
                    .unwrap_or(1);
                let team = assign_team_for_join(&world, &uuid, persisted_team);
                let fresh = crate::network::units::respawn::fresh_profile(
                    &world,
                    team,
                    player_id,
                    unit_id,
                    uuid.clone(),
                );
                let (spawn_x, spawn_y) = (fresh.x, fresh.y);
                let no_spawn = fresh.dead;
                let mut combat = world
                    .player_profiles
                    .get(&uuid)
                    .filter(|p| p.team == team)
                    .map(|profile| profile.clone())
                    .unwrap_or(fresh);
                combat.player_id = player_id;
                combat.unit_id = unit_id;
                let kind = crate::network::combat::avatar::core_ship_type(&world, &combat);
                combat.core_kind = Some(kind);
                if !combat.payloads.is_empty() {
                    let used: f32 = combat
                        .payloads
                        .iter()
                        .map(crate::network::economy::payload::payload_used_of)
                        .sum();
                    if combat.dead
                        || used > crate::network::economy::payload::payload_capacity(kind) + 0.001
                    {
                        combat.payloads.clear();
                    }
                }
                if no_spawn {
                    crate::network::units::respawn::join_without_core(&mut combat);
                }
                world.players.insert(unit_id, combat.clone());
                world.player_profiles.insert(uuid.clone(), combat.clone());
                world.persistence_dirty.store(true, Ordering::Relaxed);
                let projection = project_world(&world)?;
                transferred = Some(projection.map);
                let template = projection.template;

                let world_stream = crate::engine::world_stream::personalize_for_session(
                    &template,
                    crate::engine::world_stream::StreamPlayer {
                        id: player_id,
                        name: &connect.name,
                        color: connect.color | 0xff,
                        position: Some((combat.x, combat.y)),
                        team,
                        admin: is_admin_player,
                    },
                    (
                        world.game_state.wave.load(Ordering::Relaxed),
                        *world.game_state.wave_time.read(),
                        world.game_state.simulation_time.tick(),
                    ),
                    world.game_state.extras.rand_seeds(),
                    Some(&world),
                )?;
                let session = SessionPlayer {
                    id: player_id,
                    controlled_unit: crate::network::world::ControlledUnit::Core,
                    unit_id,
                    uuid,
                    name: connect.name,
                    color: connect.color | 0xff,
                    last_snapshot: -1,
                    viewport: [0.; 4],
                    x: combat.x,
                    y: combat.y,
                    mouse_x: spawn_x,
                    mouse_y: spawn_y,
                    rotation: 90.0,
                    velocity_x: 0.0,
                    velocity_y: 0.0,
                    boosting: false,
                    shooting: false,
                    building: true,
                    last_command: None,
                    docked_type: None,
                    active_plans: HashSet::new(),
                    mining_position: None,
                    mining_progress: 0.0,

                    carried_item: -1,
                    carried_amount: 0,
                    preview_plan_group: -1,
                    preview_plans: Vec::new(),
                    weapon_aim: None,
                    selection: Default::default(),
                    admin: is_admin_player,
                    chat_rate: crate::network::listener::ChatRateLimiter::new(),
                };
                session_player = Some(session);
                send_world_stream(&mut writer, &world_stream).await?;
                awaiting_confirm = true;
            }
            Ok(Packet::Unknown {
                id: CONNECT_CONFIRM_PACKET_ID,
                ..
            }) => {
                if joined && !awaiting_confirm {
                    continue;
                }
                let active = login.as_mut().ok_or_else(|| {
                    Error::new(ErrorKind::InvalidData, "ConnectConfirm before admission")
                })?;
                joined = true;
                awaiting_confirm = false;
                let refreshed = std::mem::take(&mut refreshing);
                info!("Client {} finished loading the world", peer);
                // A /sync clears the client's world without resetting its
                // outgoing sequence, possession, unit or active builder.
                if let Some(player) = session_player.as_mut().filter(|_| !refreshed) {
                    // WorldDataBegin (host hot-swap) reloads the client. Accept
                    // the next ClientSnapshot even if lastSent restarted at 0.
                    player.last_snapshot = -1;
                    player.active_plans.clear();
                    if let Some(profile) = world.player_profiles.get(&player.uuid) {
                        player.unit_id = profile.unit_id;
                        player.x = profile.x;
                        player.y = profile.y;
                    }
                }
                let player = session_player.as_ref().ok_or_else(|| {
                    Error::new(
                        ErrorKind::InvalidData,
                        "ConnectConfirm before ConnectPacket",
                    )
                })?;
                active.confirm(
                    &world.game_state.players_count,
                    &player.name,
                    &peer.ip().to_string(),
                    player.unit_id,
                );
                // A world transfer can outlive its spawn point. Never clear
                // an existing pilot when a /sync refreshes the same session.
                if !refreshed {
                    crate::network::units::respawn::confirm_join(&world, player);
                }
                world.player_sessions.insert(player.unit_id, player.clone());
                crate::network::simulation::teams::assignment::confirmed(&world, player.id);
                if !refreshed {
                    send_player_spawn(&mut writer, player, &world).await?;
                }
                send_all_player_snapshots(&mut writer, &world, player_team(&world, player)).await?;
                let baseline = transferred.take();
                replay::reconcile_tiles(&mut writer, &world, baseline.as_deref()).await?;
                drop(baseline);
                replay_pending_breaks(&mut writer, &world).await?;
                send_state_snapshot(&mut writer, &world.game_state, &world).await?;
                let power = compute_power_efficiency(&world);
                for frame in encode_block_snapshots(&world, &power)? {
                    writer.write_all(&frame).await?;
                }
                // Round 74f: power-node configs AFTER the block snapshots —
                // the 158.1 client only activates/merges node power graphs
                // through the PowerNode config handler (Building.add never
                // runs for update=false nodes), so links arriving only via
                // snapshots leave the node at "+0/s" and its linked
                // machines unpowered client-side.
                // Snapshot power-node configs before any `.await`: DashMap
                // `iter()` holds a per-shard lock, and a live iterator across
                // `write_all` would keep that lock suspended.
                let mut node_frames = Vec::new();
                for tile in world.tiles.iter() {
                    if crate::network::buildings::power::is_power_node(tile.block)
                        && !tile.power_links.is_empty()
                    {
                        let position = tile.position;
                        let config = tile.config.clone();
                        if let Ok(frame) = encode_tile_config_frame(player, position, &config) {
                            node_frames.push(frame);
                        }
                    }
                }
                for frame in node_frames {
                    writer.write_all(&frame).await?;
                }
                replay_active_projectiles(&mut writer, &world).await?;
                // A client joining while the game is already over must see
                // the game-over condition (the packet is only broadcast at
                // the moment the game ends; without this re-send the client
                // hangs on a frozen world with no game-over screen).
                if world.game_state.game_over.load(Ordering::Relaxed) {
                    let winner = *world.strategy.winner.lock();
                    let winner = winner.unwrap_or_else(|| world.wave_rules.read().wave_team);
                    send_generated_packet(
                        &mut writer,
                        UPDATE_GAME_OVER_PACKET_ID,
                        &[winner],
                        false,
                    )
                    .await?;
                }
            }
            Ok(Packet::Unknown {
                id: CLIENT_SNAPSHOT_PACKET_ID,
                payload,
            }) => {
                let snapshot = decode_client_snapshot(&payload)?;
                let player = session_player.as_mut().ok_or_else(|| {
                    Error::new(ErrorKind::InvalidData, "snapshot before ConnectPacket")
                })?;
                // Official NetServer.clientSnapshot copies the plan queue
                // before the unit-id check. Plans still apply when the
                // snapshot unit is not Player.writeSync's unit (possessed
                // Mono, or a stale id). The live Alpha path uses the same
                // apply_build_plans. Motion still requires a matching unit.
                if !crate::network::wire::client_snapshot::client_snapshot_is_current(
                    player, &snapshot,
                ) {
                    crate::network::buildings::construction::record_snapshot_rejected();
                } else {
                    let alive = world
                        .players
                        .get(&player.unit_id)
                        .is_none_or(|combat| !combat.dead);
                    // The control sample and build queue precede the unit-ID
                    // check. Ignore displacement when the client reports a
                    // different body, and keep range checks on the live one.
                    let now = std::time::Instant::now();
                    let elapsed_ms = now
                        .duration_since(last_client_snapshot_time)
                        .as_millis()
                        .min(1500) as u64;
                    last_client_snapshot_time = now;
                    if alive {
                        if let Some(combat) = world.players.get(&player.unit_id) {
                            player.x = combat.x;
                            player.y = combat.y;
                        }
                        let motion = crate::network::wire::client_snapshot::client_snapshot_applies(
                            player, &snapshot,
                        );
                        let strict = world.game_state.strict_mode.load(Ordering::Relaxed);
                        // M3: a correction beyond the official 112-unit
                        // threshold returns the authoritative position to
                        // push back to this client via SetPosition(110).
                        let correction = apply_controlled_client_snapshot(
                            player, &snapshot, &world, strict, elapsed_ms,
                        );
                        if let Some((x, y)) = correction {
                            let mut payload = Vec::new();
                            crate::network::codec::Writes::write_f(&mut payload, x)?;
                            crate::network::codec::Writes::write_f(&mut payload, y)?;
                            let frame =
                                frame_generated_packet(SET_POSITION_PACKET_ID, &payload, false)?;
                            if let Some(connection) = connections.get(&connection_id) {
                                enqueue_outbound(&connection, frame, true);
                            }
                        }
                        if motion {
                            if let Some(mut combat) = world.players.get_mut(&player.unit_id) {
                                combat.x = player.x;
                                combat.y = player.y;
                                let profile = combat.clone();
                                let uuid = profile.uuid.clone();
                                drop(combat);
                                world.player_profiles.insert(uuid, profile);
                                world.persistence_dirty.store(true, Ordering::Relaxed);
                            }
                        }
                    } else {
                        player.last_snapshot = snapshot.snapshot_id;
                        player.selection = snapshot.selection;
                        player.viewport = snapshot.viewport;
                        player.building = false;
                        player.shooting = false;
                        player.weapon_aim = None;
                        player.boosting = false;
                        player.mouse_x = snapshot.mouse_x;
                        player.mouse_y = snapshot.mouse_y;
                    }
                    crate::network::wire::client_snapshot::publish_input(&world, player);
                    if alive
                        && player
                            .controlled_unit
                            .building_position()
                            .is_none_or(|pos| {
                                crate::network::buildings::build_tower::pilot(&world, pos, player)
                                    .is_some()
                            })
                    {
                        if snapshot.plans.iter().any(|plan| plan.breaking) {
                            crate::network::buildings::construction::record_break_plan_seen();
                        }
                        apply_build_plans(
                            player,
                            &snapshot.plans,
                            &world,
                            &connections,
                            &admin,
                            snapshot.building,
                        )?;
                    }
                    if let Some(mut live) =
                        world.player_sessions.get_mut(&player.unit_id).filter(|s| {
                            s.id == player.id && s.controlled_unit == player.controlled_unit
                        })
                    {
                        live.active_plans.clone_from(&player.active_plans);
                    }
                }
            }
            Ok(Packet::Unknown {
                id: COMMAND_BUILDING_PACKET_ID,
                payload,
            }) if joined => {
                let player = session_player.as_ref().ok_or_else(|| {
                    Error::new(
                        ErrorKind::InvalidData,
                        "CommandBuilding before ConnectPacket",
                    )
                })?;
                let (buildings, target_x, target_y) = decode_command_building(&payload)?;
                let actor_team = player_team(&world, player);
                // Official InputHandler.commandBuilding runs
                // `admins.allowAction(player, ActionType.commandBuilding)`.
                match session_action_allowed(
                    &admin,
                    player,
                    &connections,
                    crate::state::administration::ActionType::CommandBuilding,
                    None,
                    None,
                    None,
                ) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(frame) => {
                        writer.write_all(&frame).await?;
                        return Err(Error::new(
                            ErrorKind::ConnectionAborted,
                            "kicked by anti-spam",
                        ));
                    }
                }
                if apply_command_building_for_team(
                    &world, actor_team, &buildings, target_x, target_y,
                ) {
                    world.persistence_dirty.store(true, Ordering::Relaxed);
                }
                forward_call(
                    &connections,
                    connection_id,
                    encode_command_building_frame(player, &buildings, target_x, target_y)?,
                );
            }
            Ok(Packet::Unknown {
                id: COMMAND_UNITS_PACKET_ID,
                payload,
            }) if joined => {
                let player = session_player.as_ref().ok_or_else(|| {
                    Error::new(ErrorKind::InvalidData, "CommandUnits before ConnectPacket")
                })?;
                let request = decode_command_units(&payload)?;
                let actor_team = player_team(&world, player);
                // Official InputHandler.commandUnits runs
                // `admins.allowAction(player, ActionType.commandUnits)`.
                match session_action_allowed(
                    &admin,
                    player,
                    &connections,
                    crate::state::administration::ActionType::CommandUnits,
                    None,
                    None,
                    None,
                ) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(frame) => {
                        writer.write_all(&frame).await?;
                        return Err(Error::new(
                            ErrorKind::ConnectionAborted,
                            "kicked by anti-spam",
                        ));
                    }
                }
                if crate::network::decoders::apply_player_commands(
                    &world, player.id, actor_team, &request,
                ) {
                    world.persistence_dirty.store(true, Ordering::Relaxed);
                }
                forward_call(
                    &connections,
                    connection_id,
                    encode_command_units_frame(player, &payload)?,
                );
            }
            Ok(Packet::Unknown {
                id: SET_UNIT_COMMAND_PACKET_ID,
                payload,
            }) if joined => {
                let player = session_player.as_ref().ok_or_else(|| {
                    Error::new(
                        ErrorKind::InvalidData,
                        "SetUnitCommand before ConnectPacket",
                    )
                })?;
                let (unit_ids, command) = decode_set_unit_command(&payload)?;
                let actor_team = player_team(&world, player);
                if apply_set_unit_command_for_team(&world, actor_team, &unit_ids, command) {
                    world.persistence_dirty.store(true, Ordering::Relaxed);
                }
                forward_call(
                    &connections,
                    connection_id,
                    encode_set_unit_command_frame(player, &payload)?,
                );
            }
            Ok(Packet::Unknown {
                id: SET_UNIT_STANCE_PACKET_ID,
                payload,
            }) if joined => {
                let player = session_player.as_ref().ok_or_else(|| {
                    Error::new(ErrorKind::InvalidData, "SetUnitStance before ConnectPacket")
                })?;
                let (unit_ids, stance, enable) = decode_set_unit_stance(&payload)?;
                let actor_team = player_team(&world, player);
                if apply_set_unit_stance_for_team(&world, actor_team, &unit_ids, stance, enable) {
                    world.persistence_dirty.store(true, Ordering::Relaxed);
                }
                forward_call(
                    &connections,
                    connection_id,
                    encode_set_unit_stance_frame(player, &payload)?,
                );
            }
            Ok(Packet::Unknown {
                id: REQUEST_BLOCK_SNAPSHOT_PACKET_ID,
                payload,
            }) if joined => {
                use crate::network::buildings::construction::apply_build_plans;
                use crate::network::buildings::construction::encode_begin_break;
                use crate::network::buildings::construction::encode_begin_place;
                use crate::network::buildings::construction::remove_team_plan;
                use crate::network::codec::{
                    read_packet, write_tcp_packet, Reads, FRAMEWORK_MESSAGE_ID, MAX_PACKET_SIZE,
                };
                use crate::network::economy::compute_power_efficiency;
                use crate::network::economy::payload::{
                    apply_request_build_payload, apply_request_drop_payload,
                    apply_request_unit_payload,
                };
                use crate::network::listener::apply_client_snapshot;
                use crate::network::listener::apply_rotate_block;
                use crate::network::listener::apply_tile_config;
                use crate::network::listener::broadcast_player_snapshot;
                use crate::network::listener::broadcast_respawn;
                use crate::network::listener::deposit_player_inventory;
                use crate::network::listener::encode_block_snapshot;
                use crate::network::listener::encode_construct_block_snapshot_with_previous;
                use crate::network::listener::encode_construct_finish;
                use crate::network::listener::encode_rotate_block_frame;
                use crate::network::listener::encode_take_items_frame;
                use crate::network::listener::encode_tile_config_frame;
                use crate::network::listener::encode_transfer_item_to_frame;
                use crate::network::listener::player_team;
                use crate::network::listener::request_block_snapshot_target;
                use crate::network::listener::respawn_session_player;
                use crate::network::listener::unit_control_allowed;
                use crate::network::listener::valid_client_noop_payload;
                use crate::network::listener::withdraw_items_to_player;
                use crate::network::listener::SnapshotTarget;
                use crate::network::packets::Packet;
                use crate::network::protocol::*;
                use crate::network::world::core_position_for_team;
                use tracing::{debug, info, warn};
                let mut input = std::io::Cursor::new(payload);
                let position = input.read_i()?;
                // Official NetServer.requestBlockSnapshot (158.1): the
                // snapshot is sent only when `build.team == player.team()`.
                // The actor's team is resolved from the live session state
                // (SOL-002), never from the packet, and the same gate applies
                // to in-progress constructs so enemy plans are not leaked.
                let player = session_player.as_ref().ok_or_else(|| {
                    Error::new(
                        ErrorKind::InvalidData,
                        "RequestBlockSnapshot before ConnectPacket",
                    )
                })?;
                let actor_team = player_team(&world, player);
                match request_block_snapshot_target(&world, position, actor_team) {
                    SnapshotTarget::PendingBuild(build) => {
                        let live = world
                            .tiles
                            .get(&build.position)
                            .filter(|tile| {
                                tile.team == actor_team
                                    && crate::network::buildings::is_construct_block(tile.block)
                            })
                            .map(|tile| tile.clone());
                        let frame = if let Some(tile) = live {
                            // Preserve the actual per-item balances, just like
                            // the periodic snapshot and the save writer.
                            encode_block_snapshot(&world, &tile, &std::collections::HashMap::new())?
                                .ok_or_else(|| {
                                    Error::new(
                                        ErrorKind::InvalidData,
                                        "unrecognized ConstructBlock",
                                    )
                                })?
                        } else {
                            let progress =
                                crate::network::buildings::construction::pending_construct_progress(
                                    &world, &build,
                                );
                            let cost = world.wave_rules.read().build_cost_multiplier.max(0.0);
                            encode_construct_block_snapshot_with_previous(
                                build.position,
                                build.block,
                                build.rotation,
                                build.team,
                                build.previous_block.max(0),
                                progress,
                                cost,
                            )?
                        };
                        send_response(&mut writer, &udp_socket, endpoint(), &frame).await?;
                    }
                    SnapshotTarget::PendingBreak(build) => {
                        let rotation = dynamic_at(&world, build.position)
                            .map(|tile| tile.rotation)
                            .unwrap_or(0);
                        let progress =
                            crate::network::buildings::construction::pending_break_progress(
                                &world, &build,
                            );
                        let cost_mult = world.wave_rules.read().build_cost_multiplier.max(0.0);
                        let frame = encode_construct_block_snapshot_with_previous(
                            build.position,
                            build.block,
                            rotation,
                            effective_building_team(&world, build.position),
                            build.block,
                            progress,
                            cost_mult,
                        )?;
                        send_response(&mut writer, &udp_socket, endpoint(), &frame).await?;
                    }
                    SnapshotTarget::Building(tile) => {
                        let power = compute_power_efficiency(&world);
                        if let Some(frame) = encode_block_snapshot(&world, &tile, &power)? {
                            send_response(&mut writer, &udp_socket, endpoint(), &frame).await?;
                        }
                    }
                    SnapshotTarget::None => {}
                }
            }
            Ok(Packet::Unknown {
                id: REQUEST_ITEM_PACKET_ID,
                payload,
            }) if joined => {
                let player = session_player.as_mut().ok_or_else(|| {
                    Error::new(ErrorKind::InvalidData, "RequestItem before ConnectPacket")
                })?;
                let (position, item, amount) = decode_request_item(&payload)?;
                // Official InputHandler.withdrawItem runs
                // `admins.allowAction(player, ActionType.withdrawItem)`.
                match session_action_allowed(
                    &admin,
                    player,
                    &connections,
                    crate::state::administration::ActionType::WithdrawItem,
                    Some(position),
                    None,
                    None,
                ) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(frame) => {
                        writer.write_all(&frame).await?;
                        return Err(Error::new(
                            ErrorKind::ConnectionAborted,
                            "kicked by anti-spam",
                        ));
                    }
                }
                if let Some((origin, taken)) =
                    withdraw_items_to_player(player, &world, position, item, amount)
                {
                    world.player_sessions.insert(player.unit_id, player.clone());
                    broadcast(
                        &connections,
                        encode_take_items_frame(
                            origin,
                            item,
                            taken,
                            player
                                .controlled_unit
                                .standard_id()
                                .unwrap_or(player.unit_id),
                        )?,
                    );
                    forward_call(
                        &connections,
                        connection_id,
                        request_item_call(player.id, origin, item, amount)?,
                    );
                    broadcast_player_snapshot(player, &world, &connections)?;
                    let tile_snapshot = world.tiles.get(&origin).map(|t| t.clone());
                    if let Some(tile) = tile_snapshot {
                        let power = compute_power_efficiency(&world);
                        if let Some(snapshot_frame) = encode_block_snapshot(&world, &tile, &power)?
                        {
                            broadcast(&connections, snapshot_frame);
                        }
                    }
                    world.persistence_dirty.store(true, Ordering::Relaxed);
                }
            }
            Ok(Packet::Unknown {
                id: ROTATE_BLOCK_PACKET_ID,
                payload,
            }) if joined => {
                let player = session_player.as_ref().ok_or_else(|| {
                    Error::new(ErrorKind::InvalidData, "RotateBlock before ConnectPacket")
                })?;
                let (position, direction) = decode_rotate_block(&payload)?;
                // Official InputHandler.rotateBlock runs
                // `admins.allowAction(player, ActionType.rotate)` before the
                // rotation (SOL-002/004/P0-4).
                match session_action_allowed(
                    &admin,
                    player,
                    &connections,
                    crate::state::administration::ActionType::Rotate,
                    Some(position),
                    None,
                    None,
                ) {
                    Ok(true) => {
                        if let Some(origin) =
                            apply_rotate_block(player, &world, position, direction)
                        {
                            forward_call(
                                &connections,
                                connection_id,
                                encode_rotate_block_frame(player, origin, direction)?,
                            );
                            world.persistence_dirty.store(true, Ordering::Relaxed);
                        }
                    }
                    Ok(false) => {}
                    Err(frame) => {
                        writer.write_all(&frame).await?;
                        return Err(Error::new(
                            ErrorKind::ConnectionAborted,
                            "kicked by anti-spam",
                        ));
                    }
                }
            }
            Ok(Packet::Unknown {
                id: TRANSFER_INVENTORY_PACKET_ID,
                payload,
            }) if joined => {
                let player = session_player.as_mut().ok_or_else(|| {
                    Error::new(
                        ErrorKind::InvalidData,
                        "TransferInventory before ConnectPacket",
                    )
                })?;
                let position = decode_building_reference(&payload, "TransferInventory")?;
                // Official InputHandler.depositItem runs
                // `admins.allowAction(player, ActionType.depositItem)`.
                match session_action_allowed(
                    &admin,
                    player,
                    &connections,
                    crate::state::administration::ActionType::DepositItem,
                    Some(position),
                    None,
                    None,
                ) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(frame) => {
                        writer.write_all(&frame).await?;
                        return Err(Error::new(
                            ErrorKind::ConnectionAborted,
                            "kicked by anti-spam",
                        ));
                    }
                }
                if let Some((origin, item, transferred)) =
                    deposit_player_inventory(player, &world, position, &mut deposit_rate)
                {
                    world.player_sessions.insert(player.unit_id, player.clone());
                    broadcast(
                        &connections,
                        encode_transfer_item_to_frame(
                            player
                                .controlled_unit
                                .standard_id()
                                .unwrap_or(player.unit_id),
                            item,
                            transferred,
                            player.x,
                            player.y,
                            origin,
                        )?,
                    );
                    forward_call(
                        &connections,
                        connection_id,
                        player_call(
                            TRANSFER_INVENTORY_PACKET_ID,
                            player.id,
                            &origin.to_be_bytes(),
                        )?,
                    );
                    broadcast_player_snapshot(player, &world, &connections)?;
                    world.persistence_dirty.store(true, Ordering::Relaxed);
                }
            }
            Ok(Packet::Unknown {
                id: UNIT_CLEAR_PACKET_ID,
                payload,
            }) if joined => {
                if !payload.is_empty() {
                    return Err(Error::new(
                        ErrorKind::InvalidData,
                        "UnitClear packet must be empty",
                    ));
                }
                let player = session_player.as_mut().ok_or_else(|| {
                    Error::new(ErrorKind::InvalidData, "UnitClear before ConnectPacket")
                })?;
                // Official InputHandler.unitClear runs
                // `admins.allowAction(player, ActionType.respawn)`.
                match session_action_allowed(
                    &admin,
                    player,
                    &connections,
                    crate::state::administration::ActionType::Respawn,
                    None,
                    None,
                    None,
                ) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(frame) => {
                        writer.write_all(&frame).await?;
                        return Err(Error::new(
                            ErrorKind::ConnectionAborted,
                            "kicked by anti-spam",
                        ));
                    }
                }
                let cleared = crate::network::listener::unit_clear_session_player(player, &world);
                forward_call(
                    &connections,
                    connection_id,
                    player_call(UNIT_CLEAR_PACKET_ID, player.id, &[])?,
                );
                if let Some(old_unit_id) = cleared {
                    broadcast_respawn(&connections, player, &world, Some(old_unit_id))?;
                    world.persistence_dirty.store(true, Ordering::Relaxed);
                } else {
                    broadcast_player_snapshot(player, &world, &connections)?;
                    world.persistence_dirty.store(true, Ordering::Relaxed);
                }
            }
            Ok(Packet::Unknown {
                id: TILE_CONFIG_PACKET_ID,
                payload,
            }) if joined => {
                let player = session_player.as_ref().ok_or_else(|| {
                    Error::new(ErrorKind::InvalidData, "TileConfig before ConnectPacket")
                })?;
                if let Some((position, config)) = decode_tile_config(&payload)? {
                    debug!(
                        "TileConfig from {}: pos={position} config={config:?}",
                        player.name
                    );
                    // Official InputHandler.tapConfig runs
                    // `admins.allowAction(player, ActionType.configure)`
                    // before applying the config (P0-4).
                    match session_action_allowed(
                        &admin,
                        player,
                        &connections,
                        crate::state::administration::ActionType::Configure,
                        Some(position),
                        None,
                        None,
                    ) {
                        Ok(true) => {
                            if apply_tile_config(player, &world, position, &config) {
                                let frame = encode_tile_config_frame(player, position, &config)?;
                                forward_call(&connections, connection_id, frame);
                                world.persistence_dirty.store(true, Ordering::Relaxed);
                            }
                        }
                        Ok(false) => {}
                        Err(frame) => {
                            writer.write_all(&frame).await?;
                            return Err(Error::new(
                                ErrorKind::ConnectionAborted,
                                "kicked by anti-spam",
                            ));
                        }
                    }
                }
            }
            Ok(Packet::Unknown {
                id: PING_PACKET_ID,
                payload,
            }) if payload.len() == 8 => {
                // PingResponse is a reliable RPC in both registered profiles.
                send_generated_packet_prefer_udp(
                    &udp_socket,
                    endpoint(),
                    &mut writer,
                    PING_RESPONSE_PACKET_ID,
                    &payload,
                    false,
                )
                .await?;
            }
            Ok(Packet::Unknown {
                id: SEND_CHAT_PACKET_ID,
                payload,
            }) if joined && !awaiting_confirm => {
                let Some(player) = session_player.as_mut() else {
                    continue;
                };
                player.admin = login.as_ref().is_some_and(ClientLogin::is_admin);
                match receive_chat(
                    &world,
                    &connections,
                    player,
                    &payload,
                    &admin,
                    opened.elapsed(),
                )? {
                    ChatAction::Handled => {}
                    ChatAction::Refresh => {
                        transferred = Some(
                            replay::refresh_world(&mut writer, &world, player, player.admin)
                                .await?,
                        );
                        refreshing = true;
                        awaiting_confirm = true;
                    }
                    ChatAction::Disconnect {
                        reason,
                        duration,
                        blacklist,
                        warning,
                    } => {
                        let ip = peer.ip().to_string();
                        if blacklist {
                            admin.blacklist_flood(&ip);
                        }
                        admin.handle_kicked(&player.uuid, &ip, duration);
                        if let Some(frame) = warning {
                            writer.write_all(&frame).await?;
                        }
                        writer.write_all(&kick_reason_frame(&reason)?).await?;
                        return Ok(());
                    }
                }
            }
            Ok(Packet::Unknown {
                id: DROP_ITEM_PACKET_ID,
                payload,
            }) if joined => {
                let _angle = decode_drop_item(&payload)?;
                let player = session_player.as_mut().ok_or_else(|| {
                    Error::new(ErrorKind::InvalidData, "DropItem before ConnectPacket")
                })?;
                // Official InputHandler.dropItem clears the carried stack; the
                // dropped item lands as an effect for all clients.
                if player.carried_item >= 0 && player.carried_amount > 0 {
                    player.carried_item = -1;
                    player.carried_amount = 0;
                    crate::network::wire::transfer::store_controlled_stack(&world, player);
                    world.player_sessions.insert(player.unit_id, player.clone());
                    broadcast_player_snapshot(player, &world, &connections)?;
                    world.persistence_dirty.store(true, Ordering::Relaxed);
                }
            }
            Ok(Packet::Unknown {
                id: DELETE_PLANS_PACKET_ID,
                payload,
            }) if joined => {
                let player = session_player.as_mut().ok_or_else(|| {
                    Error::new(ErrorKind::InvalidData, "DeletePlans before ConnectPacket")
                })?;
                let positions = decode_delete_plans(&payload)?;
                if positions.is_empty() {
                    continue;
                }
                // M5: official InputHandler.removePlanned runs
                // `admins.allowAction(player, ActionType.removePlanned)`
                // (JAR bytecode offsets 0-28) before removing team plans.
                match session_action_allowed_full(
                    &admin,
                    player,
                    &connections,
                    crate::state::administration::ActionType::RemovePlanned,
                    &positions,
                    &[],
                    &[],
                ) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(frame) => {
                        writer.write_all(&frame).await?;
                        return Err(Error::new(
                            ErrorKind::ConnectionAborted,
                            "kicked by anti-spam",
                        ));
                    }
                }
                // InputHandler.deletePlans targets the team's rebuild list.
                // Active unit queues and paid ConstructBlocks are independent.
                let team = player_team(&world, player);
                for position in &positions {
                    remove_team_plan(&world, team, (position >> 16) as i16, *position as i16);
                }
                let frame = encode_delete_plans_forward(player.id, &positions)?;
                forward_call(&connections, connection_id, frame);
            }
            Ok(Packet::Unknown {
                id: PING_LOCATION_PACKET_ID,
                payload,
            }) if joined => {
                let player = session_player.as_ref().ok_or_else(|| {
                    Error::new(ErrorKind::InvalidData, "PingLocation before ConnectPacket")
                })?;
                let (x, y, text) = decode_ping_location(&payload)?;
                // M5: official InputHandler.pingLocation runs
                // `admins.allowAction(player, ActionType.pingLocation)`
                // (JAR bytecode offsets 0-28); without the gate this RPC was
                // an unbounded broadcast amplifier.
                match session_action_allowed(
                    &admin,
                    player,
                    &connections,
                    crate::state::administration::ActionType::PingLocation,
                    None,
                    None,
                    None,
                ) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(frame) => {
                        writer.write_all(&frame).await?;
                        return Err(Error::new(
                            ErrorKind::ConnectionAborted,
                            "kicked by anti-spam",
                        ));
                    }
                }
                let frame = encode_ping_location_forward(player.id, x, y, text.as_deref())?;
                forward_call(&connections, connection_id, frame);
            }
            Ok(Packet::Unknown {
                id: UNIT_CONTROL_PACKET_ID,
                payload,
            }) if joined => {
                let player = session_player.as_mut().ok_or_else(|| {
                    Error::new(ErrorKind::InvalidData, "UnitControl before ConnectPacket")
                })?;
                let (control_type, id) = decode_unit_control(&payload)?;
                let valid = unit_control_allowed(&world, &admin, player, control_type, id);
                if valid {
                    let Some(previous) = apply_unit_control(&world, player, control_type, id)
                    else {
                        continue;
                    };
                    let controlled_id = match player.controlled_unit {
                        crate::network::world::ControlledUnit::Building(position) => position,
                        crate::network::world::ControlledUnit::Standard(unit_id) => unit_id,
                        crate::network::world::ControlledUnit::Core => id,
                    };
                    if previous == crate::network::world::ControlledUnit::Core {
                        broadcast(&connections, encode_unit_despawn_frame(player, previous)?);
                    }
                    let frame =
                        encode_unit_control_forward(player.id, control_type, controlled_id)?;
                    forward_call(&connections, connection_id, frame);
                    broadcast_player_snapshot(player, &world, &connections)?;
                    // The controlled unit's controller tag changes from
                    // CommandAI to Player immediately; do not wait for the
                    // next 50 ms periodic entity batch.
                    use crate::network::wire::visibility::{emit, Scope};
                    emit(&world, &connections, Scope::Units)?;
                    world.persistence_dirty.store(true, Ordering::Relaxed);
                }
            }
            Ok(Packet::Unknown {
                id: CLIENT_PLAN_SNAPSHOT_PACKET_ID,
                payload,
            }) if joined => {
                let player = session_player.as_mut().ok_or_else(|| {
                    Error::new(
                        ErrorKind::InvalidData,
                        "ClientPlanSnapshot before ConnectPacket",
                    )
                })?;
                let (group_id, plans_raw) = decode_client_plan_snapshot(&payload)?;
                player.preview_plan_group = group_id;
                player.preview_plans = plans_raw;
                let frame = encode_client_plan_snapshot_received(
                    player.id,
                    group_id,
                    &player.preview_plans,
                )?;
                // Official forwarding is team-scoped (SOL-002): plan previews
                // must not leak to enemy players in PvP/Attack. The sender's
                // own team is resolved from the live authoritative player
                // state, never from the packet.
                let actor_team = player_team(&world, player);
                broadcast_plan_snapshot_team(&world, &connections, player.id, actor_team, frame);
            }
            Ok(Packet::Unknown {
                id: BUILDING_CONTROL_SELECT_PACKET_ID,
                payload,
            }) if joined => {
                let player = session_player.as_mut().ok_or_else(|| {
                    Error::new(
                        ErrorKind::InvalidData,
                        "BuildingControlSelect before ConnectPacket",
                    )
                })?;
                // InputHandler.buildingControlSelect invokes the generated
                // UnitBuildingControlSelect call (packet 140), then the
                // building's onControlSelect. The core implementation clears
                // the possessed unit and requests a fresh core unit.
                let build = decode_building_control_select(&payload)?;
                match session_action_allowed(
                    &admin,
                    player,
                    &connections,
                    crate::state::administration::ActionType::BuildSelect,
                    Some(build),
                    None,
                    None,
                ) {
                    Ok(true) if building_control_select_allowed(&world, player, build) => {
                        let before = player.controlled_unit;
                        broadcast(
                            &connections,
                            encode_unit_building_control_select_frame(player, before, build)?,
                        );
                        if let Some(old_unit_id) = respawn_session_player(player, &world) {
                            broadcast_respawn(&connections, player, &world, Some(old_unit_id))?;
                            world.persistence_dirty.store(true, Ordering::Relaxed);
                        }
                    }
                    Ok(true) => {}
                    Ok(false) => {}
                    Err(frame) => {
                        writer.write_all(&frame).await?;
                        return Err(Error::new(
                            ErrorKind::ConnectionAborted,
                            "kicked by anti-spam",
                        ));
                    }
                }
            }
            // These generated client calls are present in desktop 158.1 but
            // have no authoritative state to apply in this server. Consume
            // their already-delimited payloads explicitly instead of falling
            // through the generic Unknown arm. The fixed/variable lengths are
            // verified from the corresponding JAR packet write methods.
            Ok(Packet::Unknown {
                id: TILE_TAP_PACKET_ID,
                payload,
            }) => {
                if !valid_client_noop_payload(TILE_TAP_PACKET_ID, &payload) {
                    return Err(Error::new(
                        ErrorKind::InvalidData,
                        "TileTap payload must contain one packed tile position",
                    ));
                }
                debug!("Ignoring TileTap from {} (no-op)", peer);
            }
            Ok(Packet::Unknown {
                id: REQUEST_DEBUG_STATUS_PACKET_ID,
                payload,
            }) => {
                if !valid_client_noop_payload(REQUEST_DEBUG_STATUS_PACKET_ID, &payload) {
                    return Err(Error::new(
                        ErrorKind::InvalidData,
                        "RequestDebugStatus payload must be empty",
                    ));
                }
                // NetServer.requestDebugStatus is a server-only diagnostic
                // callback. It answers only after the connection has a Player;
                // a pre-connect packet is consumed but cannot receive a reply.
                let Some(player) = session_player.as_ref() else {
                    continue;
                };
                let flags = status_flags(false, joined, joined, true);
                let reliable = encode_debug_status_client(
                    DEBUG_STATUS_CLIENT_PACKET_ID,
                    flags,
                    player.last_snapshot,
                )?;
                let unreliable = encode_debug_status_client(
                    DEBUG_STATUS_CLIENT_UNRELIABLE_PACKET_ID,
                    flags,
                    player.last_snapshot,
                )?;
                writer.write_all(&reliable).await?;
                send_response(&mut writer, &udp_socket, endpoint(), &unreliable).await?;
            }
            Ok(Packet::Unknown {
                id: MENU_CHOOSE_PACKET_ID,
                payload,
            }) => {
                if !valid_client_noop_payload(MENU_CHOOSE_PACKET_ID, &payload) {
                    return Err(Error::new(
                        ErrorKind::InvalidData,
                        "MenuChoose payload must contain menu id and option",
                    ));
                }
                debug!("Ignoring MenuChoose from {} (no-op)", peer);
            }
            Ok(Packet::Unknown {
                id: TEXT_INPUT_RESULT_PACKET_ID,
                payload,
            }) => {
                if !valid_client_noop_payload(TEXT_INPUT_RESULT_PACKET_ID, &payload) {
                    return Err(Error::new(
                        ErrorKind::InvalidData,
                        "TextInputResult payload has an invalid TypeIO string",
                    ));
                }
                debug!("Ignoring TextInputResult from {} (no-op)", peer);
            }
            // -------------------------------------------------------------
            // P0-3: the 11 C->S call packets that previously fell through to
            // the generic Unknown arm. Each is decoded with its official
            // 158.1 layout; AdminRequest and SetPlayerTeamEditor have real
            // authority effects, the rest are validated no-ops matching the
            // vanilla server (mod hooks with no registered handler).
            // -------------------------------------------------------------
            Ok(Packet::Unknown {
                id: ADMIN_REQUEST_PACKET_ID,
                payload,
            }) if joined => {
                let player = session_player.as_ref().ok_or_else(|| {
                    Error::new(ErrorKind::InvalidData, "AdminRequest before ConnectPacket")
                })?;
                let (target_id, action, params) = decode_admin_request(&payload)?;
                // Official NetServer.adminRequest (158.1): only admins may
                // act, and the target must exist and not be another admin.
                if !login.as_ref().is_some_and(ClientLogin::is_admin) {
                    warn!(
                        "ACCESS DENIED: player {} attempted admin action {} without admin",
                        player.name, action
                    );
                    continue;
                }
                let target_connection_id = connection_for_player(target_id);
                // Release the connection map before sending or persisting.
                let Some(target_connection) = connections
                    .get(&target_connection_id)
                    .map(|connection| connection.clone())
                else {
                    warn!(
                        "Admin action {} on nonexistent player {}",
                        action, target_id
                    );
                    continue;
                };
                let target_session = world
                    .player_sessions
                    .iter()
                    .find(|session| session.id == target_id)
                    .map(|entry| entry.value().clone());
                let Some(target_session) = target_session else {
                    warn!("Admin action {} on unknown session {}", action, target_id);
                    continue;
                };
                if admin.connected_admin(&target_session.uuid) && target_session.uuid != player.uuid
                {
                    warn!("Admin action {} on another admin is denied", action);
                    continue;
                }
                // AdminAction ordinals: 0 kick, 1 ban, 2 trace, 3 wave, 4 switchTeam.
                match action {
                    0 | 1 => {
                        if action == 1 {
                            admin.ban_uuid(&target_session.uuid);
                            admin.ban_ip(&target_connection.ip.to_string());
                        }
                        let reason = if action == 1 {
                            KickReason::Banned
                        } else {
                            KickReason::Kick
                        };
                        let duration = reason.cooldown();
                        if target_connection.disconnect(reason) {
                            admin.handle_kicked(
                                &target_session.uuid,
                                &target_connection.ip.to_string(),
                                duration,
                            );
                        }
                        info!(
                            "Admin {} {} player {}",
                            player.name,
                            if action == 1 { "banned" } else { "kicked" },
                            target_session.name
                        );
                    }
                    2 => {
                        // Trace: TraceInfoCallPacket (134) with entity + trace.
                        let trace =
                            encode_trace_info_frame(&target_session, &target_connection, &admin)?;
                        if let Some(connection) = connections
                            .get(&connection_for_player(player.id))
                            .map(|connection| connection.clone())
                        {
                            enqueue_outbound(&connection, trace, false);
                        }
                    }
                    3 => {
                        // wave: admins may skip the wave (no verification).
                        *world.game_state.wave_time.write() = 0.0;
                        info!("Admin {} skipped the wave", player.name);
                    }
                    4 => {
                        // switchTeam: the decoder already validated the
                        // params as one TypeIO object and requires a Team.
                        let crate::network::decoders::AdminRequestParams::Team(team) = params
                        else {
                            unreachable!("decoder validated the Team param");
                        };
                        if let Some(mut combat) = world.players.get_mut(&target_session.unit_id) {
                            combat.team = team;
                            let profile = combat.clone();
                            drop(combat);
                            world
                                .player_profiles
                                .insert(target_session.uuid.clone(), profile.clone());
                        }
                        // P0-05: a team change propagates to the unit the
                        // player possesses — `PlayerComp.team(Team)` sets
                        // `unit.team(team)` (PlayerComp.java:266-271) and
                        // `PlayerComp.update` re-asserts it every tick while
                        // possessed (PlayerComp.java:224-225). Possession
                        // itself survives the change.
                        if let crate::network::world::ControlledUnit::Standard(controlled_id) =
                            target_session.controlled_unit
                        {
                            if let Some(mut unit) = world.enemies.get_mut(&controlled_id) {
                                unit.team = team;
                            }
                        }
                        broadcast_player_snapshot(&target_session, &world, &connections)?;
                        world.persistence_dirty.store(true, Ordering::Relaxed);
                        info!(
                            "Admin {} switched {} to team {}",
                            player.name, target_session.name, team
                        );
                    }
                    _ => unreachable!("action ordinal validated by decoder"),
                }
            }
            Ok(Packet::Unknown {
                id: SET_PLAYER_TEAM_EDITOR_PACKET_ID,
                payload,
            }) if joined => {
                let player = session_player.as_ref().ok_or_else(|| {
                    Error::new(
                        ErrorKind::InvalidData,
                        "SetPlayerTeamEditor before ConnectPacket",
                    )
                })?;
                // Official handleServer: HudFragment.setPlayerTeamEditor +
                // `setPlayerTeamEditor__forward(con, player, team)` — the
                // editor team visualization is broadcast to other clients.
                let team = decode_set_player_team_editor(&payload)?;
                let frame = player_call(SET_PLAYER_TEAM_EDITOR_PACKET_ID, player.id, &[team])?;
                forward_call(&connections, connection_id, frame);
            }
            Ok(Packet::Unknown {
                id: CLIENT_LOGIC_DATA_RELIABLE_PACKET_ID | CLIENT_LOGIC_DATA_UNRELIABLE_PACKET_ID,
                payload,
            }) if joined => {
                // Official NetServer.clientLogicData*: mod hook; vanilla has
                // no registered channel handlers, so this is a validated
                // no-op on the official server as well.
                let (channel, _value) = decode_client_logic_data(&payload)?;
                debug!(
                    "ClientLogicData channel '{}' from {} (no vanilla handler)",
                    channel, peer
                );
            }
            Ok(Packet::Unknown {
                id: REQUEST_BUILD_PAYLOAD_PACKET_ID,
                payload,
            }) if joined => {
                // M5: official InputHandler.requestBuildPayload (JAR
                // bytecode offsets 0-105): range check first —
                // `unit.within(build, tilesize*size*1.2f + tilesize*5f)`
                // (offsets 26-58) — then `allowAction(player, pickupBlock,
                // build.tile)` (offsets 59-105).
                let player = session_player.as_ref().ok_or_else(|| {
                    Error::new(
                        ErrorKind::InvalidData,
                        "RequestBuildPayload before ConnectPacket",
                    )
                })?;
                let position = decode_request_build_payload(&payload)?;
                match session_action_allowed(
                    &admin,
                    player,
                    &connections,
                    crate::state::administration::ActionType::PickupBlock,
                    Some(position),
                    None,
                    None,
                ) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(frame) => {
                        writer.write_all(&frame).await?;
                        return Err(Error::new(
                            ErrorKind::ConnectionAborted,
                            "kicked by anti-spam",
                        ));
                    }
                }
                let frames = apply_request_build_payload(&world, player, position);
                if !frames.is_empty() {
                    world.persistence_dirty.store(true, Ordering::Relaxed);
                }
                for frame in frames {
                    broadcast(&connections, frame);
                }
            }
            Ok(Packet::Unknown {
                id: REQUEST_DROP_PAYLOAD_PACKET_ID,
                payload,
            }) if joined => {
                // M5: official InputHandler.dropPayload runs
                // `admins.allowAction(player, ActionType.dropPayload, tile)`
                // (JAR bytecode offsets 0-74).
                let player = session_player.as_ref().ok_or_else(|| {
                    Error::new(
                        ErrorKind::InvalidData,
                        "RequestDropPayload before ConnectPacket",
                    )
                })?;
                let (x, y) = decode_request_drop_payload(&payload)?;
                // World -> tile coordinates (World.toTile = floor(v/8)).
                let tile_x = (x / 8.0).floor() as i32;
                let tile_y = (y / 8.0).floor() as i32;
                let tile_pos = (tile_x << 16) | tile_y;
                match session_action_allowed(
                    &admin,
                    player,
                    &connections,
                    crate::state::administration::ActionType::DropPayload,
                    Some(tile_pos),
                    None,
                    None,
                ) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(frame) => {
                        writer.write_all(&frame).await?;
                        return Err(Error::new(
                            ErrorKind::ConnectionAborted,
                            "kicked by anti-spam",
                        ));
                    }
                }
                let frames = apply_request_drop_payload(&world, player, x, y);
                if !frames.is_empty() {
                    world.persistence_dirty.store(true, Ordering::Relaxed);
                }
                for frame in frames {
                    broadcast(&connections, frame);
                }
            }
            Ok(Packet::Unknown {
                id: REQUEST_UNIT_PAYLOAD_PACKET_ID,
                payload,
            }) if joined => {
                // 158.1 InputHandler.requestUnitPayload has no admin gate.
                let player = session_player.as_ref().ok_or_else(|| {
                    Error::new(
                        ErrorKind::InvalidData,
                        "RequestUnitPayload before ConnectPacket",
                    )
                })?;
                let (_unit_type, id) = decode_request_unit_payload(&payload)?;
                let frames = apply_request_unit_payload(&world, player, id);
                if !frames.is_empty() {
                    world.persistence_dirty.store(true, Ordering::Relaxed);
                }
                for frame in frames {
                    broadcast(&connections, frame);
                }
            }
            Ok(Packet::Unknown {
                id:
                    SERVER_BINARY_PACKET_RELIABLE_PACKET_ID | SERVER_BINARY_PACKET_UNRELIABLE_PACKET_ID,
                payload,
            }) if joined => {
                let (packet_type, _contents) = decode_server_packet(&payload, true)?;
                debug!(
                    "ServerBinaryPacket '{}' from {} (no custom handler)",
                    packet_type, peer
                );
            }
            Ok(Packet::Unknown {
                id: SERVER_PACKET_RELIABLE_PACKET_ID | SERVER_PACKET_UNRELIABLE_PACKET_ID,
                payload,
            }) if joined => {
                let (packet_type, _contents) = decode_server_packet(&payload, false)?;
                debug!(
                    "ServerPacket '{}' from {} (no custom handler)",
                    packet_type, peer
                );
            }
            // RequestWorld finishes the pre-join asset handshake. Connected
            // clients already have a world and use the rate-limited /sync.
            Ok(Packet::Unknown {
                id: REQUEST_WORLD_PACKET_ID,
                ..
            }) if joined => {}
            Ok(Packet::Unknown {
                id: REQUEST_ASSETS_PACKET_ID,
                ..
            }) => {
                // Vanilla RequestAssets is the mod-asset catalog (NetworkIO.writeRequiredAssets).
                // Oxide 0.1 has no mods (H20); an empty catalog (count=0) keeps official
                // clients without kicking the session.
                let payload = crate::network::session::replay::empty_asset_requirement_payload()?;
                crate::network::session::replay::send_asset_requirement_stream(
                    &mut writer,
                    &payload,
                )
                .await?;
            }
            Ok(packet) => {
                // PROTOCOL-RULES rule 9: unknown/unhandled packets are
                // diagnosed (wire id, peer, phase, payload length) instead
                // of being silently dropped. Deliberate deviation: the
                // official server closes the connection on unknown ids
                // (arc.net.Server -> Connection.close); we warn and keep
                // the session alive so corrupt/modded/future clients do not
                // kill the transport (documented in PROTOCOL-RULES rule 9).
                let (label, len) = packet_id_label(&packet);
                warn!(
                    "Unhandled packet id {} from {} (phase: {}, {} bytes) — dropped",
                    label,
                    peer,
                    if joined { "joined" } else { "pre-join" },
                    len
                );
            }
            Err(err) => return Err(err),
        }
    }
}
