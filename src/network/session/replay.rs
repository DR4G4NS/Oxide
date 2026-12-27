//! Session replay/spawn/outbound transport helpers. Session facade re-exports
//! through crate::network::session::*.

use crate::network::codec::Reads;
use crate::network::listener::*;
use crate::network::wire::encode::encode_state_snapshot_for;
use crate::network::world::*;

use super::*;

/// A socket may yield the length prefix and payload in separate reads.
/// Each Tokio read is cancellation safe. Keep the number of bytes already
/// consumed outside the future so other branches of the session select can
/// win repeatedly without losing framing.
#[derive(Default)]
pub(super) struct FrameReader {
    prefix: [u8; 2],
    body: Vec<u8>,
    received: usize,
}

impl FrameReader {
    pub(super) async fn read_next_frame<R: tokio::io::AsyncRead + Unpin>(
        &mut self,
        reader: &mut R,
    ) -> std::io::Result<Vec<u8>> {
        while self.received < 2 {
            let read = reader.read(&mut self.prefix[self.received..]).await?;
            if read == 0 {
                return Err(Error::new(
                    ErrorKind::UnexpectedEof,
                    "peer closed the ArcNet length prefix",
                ));
            }
            self.received += read;
        }
        if self.body.is_empty() {
            let size = usize::from(u16::from_be_bytes(self.prefix));
            if !(1..=MAX_PACKET_SIZE).contains(&size) {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "invalid ArcNet frame length",
                ));
            }
            self.body.resize(size, 0);
        }
        while self.received - 2 < self.body.len() {
            let used = self.received - 2;
            let read = reader.read(&mut self.body[used..]).await?;
            if read == 0 {
                return Err(Error::new(
                    ErrorKind::UnexpectedEof,
                    format!(
                        "peer closed an ArcNet frame after {used}/{} bytes",
                        self.body.len()
                    ),
                ));
            }
            self.received += read;
        }
        self.received = 0;
        Ok(std::mem::take(&mut self.body))
    }
}

/// Convenience for callers reading one entire frame without interruption.
pub async fn read_frame(reader: &mut OwnedReadHalf) -> std::io::Result<Vec<u8>> {
    FrameReader::default().read_next_frame(reader).await
}

/// ArcNet framework Ping frame: [u16 len=7][b -2][b 0][i32 id][b isReply=0].
/// (len counts the bytes AFTER the u16 prefix: 1 id + 1 type + 4 id + 1 flag.)
pub fn framework_ping(id: i32) -> [u8; 9] {
    let mut frame = [0u8; 9];
    frame[0..2].copy_from_slice(&7u16.to_be_bytes());
    frame[2] = FRAMEWORK_MESSAGE_ID as u8;
    frame[3] = 0; // FrameworkMessage.Ping
    frame[4..8].copy_from_slice(&id.to_be_bytes());
    frame
}

/// ArcNet framework Ping reply: [u16 len=7][b -2][b 0][i32 id][b isReply=1].
pub fn framework_ping_reply(id: i32) -> [u8; 9] {
    let mut frame = framework_ping(id);
    frame[8] = 1;
    frame
}

/// Serializes a compressed world stream into the ArcNet `StreamBegin`
/// (packet id 0, stream type `Net.packetIdWorldStream` = 2) and `StreamChunk`
/// (packet id 1) frames. Used both for the initial connect handshake and for
/// re-streaming connected players after a hot map swap (frames are queued
/// through the per-connection outbound channel).
pub fn world_stream_frames(world: &[u8]) -> std::io::Result<Vec<Vec<u8>>> {
    let stream_id = 1i32;
    let mut begin = Vec::with_capacity(9);
    begin.extend_from_slice(&stream_id.to_be_bytes());
    begin.extend_from_slice(&(world.len() as i32).to_be_bytes());
    begin.push(2); // Net.packetIdWorldStream
    let mut frames = Vec::new();
    let mut frame = Vec::new();
    write_tcp_packet(&mut frame, 0, &begin, false)?;
    frames.push(frame);

    for chunk in world.chunks(1024) {
        let mut payload = Vec::with_capacity(chunk.len() + 6);
        payload.extend_from_slice(&stream_id.to_be_bytes());
        payload.extend_from_slice(&(chunk.len() as i16).to_be_bytes());
        payload.extend_from_slice(chunk);
        let mut frame = Vec::new();
        write_tcp_packet(&mut frame, 1, &payload, false)?;
        frames.push(frame);
    }
    Ok(frames)
}

/// Prepare the complete personalized stream before resetting the client. Write
/// the control packet and its chunks through the same reliable connection.
pub(super) async fn refresh_world(
    writer: &mut OwnedWriteHalf,
    world: &DynamicWorld,
    player: &SessionPlayer,
    admin: bool,
) -> std::io::Result<()> {
    let template = network_template_with_plans(world)?;
    let stream = crate::engine::world_stream::personalize_for_session(
        &template,
        crate::engine::world_stream::StreamPlayer {
            id: player.id,
            name: &player.name,
            color: player.color,
            position: Some((player.x, player.y)),
            team: player_team(world, player),
            admin,
        },
        (
            world.game_state.wave.load(Ordering::Relaxed),
            *world.game_state.wave_time.read(),
            f64::from(*world.game_state.simulation_time.read()),
        ),
        world.game_state.extras.rand_seeds(),
    )?;
    send_generated_packet(writer, WORLD_DATA_BEGIN_PACKET_ID, &[], false).await?;
    send_world_stream(writer, &stream).await
}

pub async fn send_world_stream(socket: &mut OwnedWriteHalf, world: &[u8]) -> std::io::Result<()> {
    for frame in world_stream_frames(world)? {
        socket.write_all(&frame).await?;
    }
    Ok(())
}

/// `NetworkIO.writeRequiredAssets`: zlib-compressed `writeInt(count)` then hashes.
/// Oxide 0.1 has no mods, so count is 0.
pub fn empty_asset_requirement_payload() -> std::io::Result<Vec<u8>> {
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write;
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(&0i32.to_be_bytes())?;
    encoder.finish()
}

pub fn asset_requirement_stream_frames(payload: &[u8]) -> std::io::Result<Vec<Vec<u8>>> {
    let stream_id = 2i32;
    let mut begin = Vec::with_capacity(9);
    begin.extend_from_slice(&stream_id.to_be_bytes());
    begin.extend_from_slice(&(payload.len() as i32).to_be_bytes());
    begin.push(4); // Net.packetIdAssetRequirementStream
    let mut frames = Vec::new();
    let mut frame = Vec::new();
    write_tcp_packet(&mut frame, 0, &begin, false)?;
    frames.push(frame);
    for chunk in payload.chunks(1024) {
        let mut body = Vec::with_capacity(chunk.len() + 6);
        body.extend_from_slice(&stream_id.to_be_bytes());
        body.extend_from_slice(&(chunk.len() as i16).to_be_bytes());
        body.extend_from_slice(chunk);
        let mut frame = Vec::new();
        write_tcp_packet(&mut frame, 1, &body, false)?;
        frames.push(frame);
    }
    Ok(frames)
}

pub async fn send_asset_requirement_stream(
    socket: &mut OwnedWriteHalf,
    payload: &[u8],
) -> std::io::Result<()> {
    for frame in asset_requirement_stream_frames(payload)? {
        socket.write_all(&frame).await?;
    }
    Ok(())
}

pub async fn send_generated_packet(
    writer: &mut OwnedWriteHalf,
    packet_id: u8,
    payload: &[u8],
    compress: bool,
) -> std::io::Result<()> {
    let frame = frame_generated_packet(packet_id, payload, compress)?;
    writer.write_all(&frame).await
}

pub async fn send_generated_packet_prefer_udp(
    udp: &Arc<UdpSocket>,
    endpoint: Option<SocketAddr>,
    writer: &mut OwnedWriteHalf,
    packet_id: u8,
    payload: &[u8],
    compress: bool,
) -> std::io::Result<()> {
    let _ = compress;
    let compress = crate::network::codec::should_lz4_compress(packet_id, payload.len());
    if let Some(endpoint) = endpoint {
        let mut datagram = Vec::with_capacity(payload.len() + 16);
        crate::network::codec::write_serialized_packet(&mut datagram, packet_id, payload)?;
        if udp.send_to(&datagram, endpoint).await.is_ok() {
            return Ok(());
        }
    }
    send_generated_packet(writer, packet_id, payload, compress).await
}

#[allow(clippy::too_many_arguments)]
pub fn encode_all_player_snapshots(world: &DynamicWorld) -> std::io::Result<Vec<Vec<u8>>> {
    use crate::network::wire::visibility::{frames, Scope};
    Ok(frames(world, None, Scope::Players)?
        .into_iter()
        .map(|(_, bytes)| bytes)
        .collect())
}

pub async fn send_player_spawn(
    writer: &mut OwnedWriteHalf,
    player: &SessionPlayer,
    world: &DynamicWorld,
) -> std::io::Result<()> {
    use crate::network::codec::Writes;

    // Snapshot the player combat state into an owned value first: a DashMap
    // `players` Ref held across `.await` (or across the packet sends) would
    // keep a shard lock suspended indefinitely and can deadlock resumptions
    // against the same shard.
    let combat = world.players.get(&player.unit_id).map(|c| c.clone());
    // PlayerSpawnCall requires a CoreBuild tile. Sending a persisted player
    // coordinate makes the official client ignore the spawn entirely. In
    // PvP the spawn tile is the player's OWN team's core.
    let team = combat.as_ref().map(|state| state.team).unwrap_or(1);
    let tile_position = core_position_for_team(world, team);
    let mut spawn = Vec::with_capacity(8);
    spawn.write_i(tile_position)?;
    spawn.write_i(player.id)?;
    send_generated_packet(writer, PLAYER_SPAWN_PACKET_ID, &spawn, false).await?;

    let snapshot = encode_initial_entity_snapshot_in(player, combat.as_ref(), Some(world))?;
    send_generated_packet(writer, ENTITY_SNAPSHOT_PACKET_ID, &snapshot, true).await
}

pub async fn send_all_player_snapshots(
    writer: &mut OwnedWriteHalf,
    world: &DynamicWorld,
    team: u8,
) -> std::io::Result<()> {
    use crate::network::wire::visibility::{frames, Scope};
    for (id, bytes) in frames(world, Some(team), Scope::Players)? {
        send_generated_packet(writer, id, &bytes, true).await?;
    }
    Ok(())
}

pub async fn send_state_snapshot(
    writer: &mut OwnedWriteHalf,
    state: &crate::state::game_state::GameState,
    world: &DynamicWorld,
) -> std::io::Result<()> {
    let payload = encode_state_snapshot_for(state, Some(world))?;
    send_generated_packet(writer, STATE_SNAPSHOT_PACKET_ID, &payload, true).await
}

pub(crate) async fn replay_active_projectiles(
    writer: &mut OwnedWriteHalf,
    world: &DynamicWorld,
) -> std::io::Result<()> {
    let mut projectiles: Vec<_> = world
        .projectiles
        .iter()
        .map(|projectile| (*projectile.key(), projectile.value().clone()))
        .collect();
    projectiles.sort_unstable_by_key(|(id, _)| *id);
    for (_, projectile) in projectiles {
        let target = (projectile.team == 1)
            .then(|| {
                world
                    .enemies
                    .get(&projectile.target_id)
                    .map(|enemy| (enemy.x, enemy.y))
            })
            .flatten();
        let payload =
            crate::network::combat::encode_projectile_replay_payload(&projectile, target)?;
        send_generated_packet(writer, CREATE_BULLET_PACKET_ID, &payload, false).await?;
    }
    Ok(())
}

pub async fn replay_dynamic_tiles(
    writer: &mut OwnedWriteHalf,
    world: &DynamicWorld,
) -> std::io::Result<()> {
    let mut snapshot: Vec<_> = world
        .tiles
        .iter()
        .map(|tile| tile.value().clone())
        .collect();
    // Clear the original map buildings before installing their replacements.
    snapshot.sort_unstable_by_key(|tile| (tile.block != 0, tile.position));
    for tile in snapshot {
        if tile.block == 0 {
            let mut payload = Vec::new();
            crate::network::codec::Writes::write_i(&mut payload, tile.position)?;
            send_generated_packet(writer, REMOVE_TILE_PACKET_ID, &payload, false).await?;
            continue;
        }
        if crate::network::buildings::construction::is_construct_block(tile.block) {
            // Player requests have a matching BeginPlace below. Autonomous
            // work and partially dismantled sites may exist solely as tiles.
            // Instantiate the correct class before the first BlockSnapshot.
            if !world.pending_builds.contains_key(&tile.position) {
                let frame = crate::network::wire::calls::encode_set_tile_frame(
                    tile.position,
                    tile.block,
                    tile.team,
                    i32::from(tile.rotation),
                )?;
                writer.write_all(&frame).await?;
            }
            continue;
        }
        let payload = crate::network::wire::encode_construct_finish_for_unit(
            -1,
            tile.position,
            tile.block,
            tile.rotation,
            tile.team,
            &tile.config,
        )?;
        send_generated_packet(writer, CONSTRUCT_FINISH_PACKET_ID, &payload, false).await?;
    }
    Ok(())
}

pub async fn replay_pending_builds(
    writer: &mut OwnedWriteHalf,
    pending_builds: &DashMap<i32, PendingBuild>,
) -> std::io::Result<()> {
    let mut snapshot: Vec<_> = pending_builds
        .iter()
        .map(|build| build.value().clone())
        .collect();
    snapshot.sort_unstable_by_key(|build| build.position);
    for pending in snapshot {
        let payload = encode_begin_place(&pending.builder, &pending)?;
        send_generated_packet(writer, BEGIN_PLACE_PACKET_ID, &payload, false).await?;
    }
    Ok(())
}

pub async fn replay_pending_breaks(
    writer: &mut OwnedWriteHalf,
    world: &DynamicWorld,
) -> std::io::Result<()> {
    let mut positions: Vec<_> = world
        .pending_breaks
        .iter()
        .filter(|p| {
            !world.tiles.get(&p.position).is_some_and(|t| {
                crate::network::buildings::construction::is_construct_block(t.block)
            })
        })
        .map(|p| {
            (
                p.position,
                p.team,
                crate::network::buildings::construction::session_builder_unit_id(&p.builder),
            )
        })
        .collect();
    positions.sort_unstable();
    for (position, team, unit) in positions {
        let payload = encode_begin_break(unit, team, position)?;
        send_generated_packet(writer, BEGIN_BREAK_PACKET_ID, &payload, false).await?;
    }
    Ok(())
}

/// Wire id + payload length of a packet for diagnostics (PROTOCOL-RULES
/// rule 9). `Packet::read` decodes ids 0/1/2/3 into typed variants, so the
/// label maps them back explicitly (the raw id is not stored in them);
/// without this the generic unhandled arm logged an empty id for
/// StreamBegin/StreamChunk/WorldStream (adversarial QA finding H3).
pub(crate) fn packet_id_label(packet: &Packet) -> (String, usize) {
    match packet {
        Packet::Unknown { id, payload } => (id.to_string(), payload.len()),
        Packet::StreamBegin(_) => ("0".into(), 0),
        Packet::StreamChunk(p) => ("1".into(), p.data.len()),
        Packet::WorldStream(_) => ("2".into(), 0),
        Packet::ConnectPacket(_) => ("3".into(), 0),
        _ => (String::new(), 0),
    }
}

#[cfg(test)]
mod stream_tests {
    use super::*;

    #[tokio::test]
    async fn snapshots_between_every_byte_do_not_lose_tcp_frame_boundaries() {
        let (mut upstream, mut socket) = tokio::io::duplex(8192);
        let mut incoming = FrameReader::default();
        let first = framework_ping(0x10203507);
        let second = kick_reason_frame(&crate::network::packets::KickReason::RecentKick).unwrap();
        let third = frame_generated_packet(SEND_MESSAGE_PACKET_ID, &[0x61; 1800], false).unwrap();
        for frame in [&first[..], &second[..], &third[..]] {
            for (index, &byte) in frame[..frame.len() - 1].iter().enumerate() {
                upstream.write_all(&[byte]).await.unwrap();
                tokio::select! {
                    biased;
                    result=incoming.read_next_frame(&mut socket) => panic!("frame ended too early: {result:?}"),
                    _=std::future::ready(()) => (),
                }
                assert_eq!(incoming.received, index + 1);
            }
            upstream.write_all(&frame[frame.len() - 1..]).await.unwrap();
            assert_eq!(
                incoming.read_next_frame(&mut socket).await.unwrap(),
                frame[2..]
            );
        }
        for frame in [&first[..], &second[..], &third[..]] {
            upstream.write_all(frame).await.unwrap();
        }
        for frame in [&first[..], &second[..], &third[..]] {
            assert_eq!(
                incoming.read_next_frame(&mut socket).await.unwrap(),
                frame[2..]
            );
        }
    }

    #[tokio::test]
    async fn short_closed_and_oversized_frames_still_fail_before_packet_dispatch() {
        for (bytes, error) in [
            (vec![], ErrorKind::UnexpectedEof),
            (vec![0], ErrorKind::UnexpectedEof),
            (vec![0, 3, 11, 12], ErrorKind::UnexpectedEof),
            (vec![0, 0], ErrorKind::InvalidData),
            (
                ((MAX_PACKET_SIZE + 1) as u16).to_be_bytes().to_vec(),
                ErrorKind::InvalidData,
            ),
        ] {
            let mut input = FrameReader::default();
            assert_eq!(
                input
                    .read_next_frame(&mut bytes.as_slice())
                    .await
                    .unwrap_err()
                    .kind(),
                error
            );
            if error == ErrorKind::InvalidData {
                assert!(input.body.is_empty());
            }
        }
        let mut frame = (MAX_PACKET_SIZE as u16).to_be_bytes().to_vec();
        frame.resize(2 + MAX_PACKET_SIZE, 33);
        let bytes = FrameReader::default()
            .read_next_frame(&mut frame.as_slice())
            .await
            .unwrap();
        assert_eq!(bytes, frame[2..]);
    }
}
