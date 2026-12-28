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
) -> std::io::Result<Arc<StreamMap>> {
    let projection = project_world(world)?;
    let template = projection.template;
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
            world.game_state.simulation_time.tick(),
        ),
        world.game_state.extras.rand_seeds(),
        Some(world),
    )?;
    send_generated_packet(writer, WORLD_DATA_BEGIN_PACKET_ID, &[], false).await?;
    send_world_stream(writer, &stream).await?;
    Ok(projection.map)
}

pub async fn send_world_stream(socket: &mut OwnedWriteHalf, world: &[u8]) -> std::io::Result<()> {
    for frame in world_stream_frames(world)? {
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
    let frame = frame_generated_packet(packet_id, payload, compress)?;
    super::send_response(writer, udp, endpoint, &frame).await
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
    let Some(core) = crate::network::units::respawn::ready_core(world, team, player.x, player.y)
        .filter(|_| combat.as_ref().is_none_or(|s| !s.dead))
    else {
        return Ok(());
    };
    let tile_position = core.position;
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
        // Locally predicted mass-driver data has no createBullet encoding.
        .filter(|p| p.bullet_id != crate::network::combat::bolts::ID)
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

fn changed_cells<T: Eq>(
    prior: &[(i32, T)],
    now: &[(i32, T)],
    changed: &mut std::collections::BTreeSet<i32>,
) {
    for (a, b) in [(prior, now), (now, prior)] {
        for (pos, value) in a {
            if b.binary_search_by_key(pos, |e| e.0).ok().map(|i| &b[i].1) != Some(value) {
                changed.insert(*pos);
            }
        }
    }
}

// SetFloor and SetTile carry layer IDs but not the config from placeEnded.
// Apply the integer config after any wall replacement. Unlike BeginPlace,
// ConstructFinish can update a layer already present on the receiver.
fn terrain_frames(
    world: &DynamicWorld,
    data: &TerrainEdits,
    changed: &std::collections::BTreeSet<i32>,
    frames: &mut Vec<Vec<u8>>,
) -> std::io::Result<()> {
    use crate::network::buildings::construction::effective_block;
    use crate::network::combat::{floor_at_tile, overlay_at_tile};
    for &pos in changed {
        let (x, y) = (pos >> 16, i32::from(pos as i16));
        let raw = data.data_at(world, pos, (y * world.width + x) as usize);
        let mut finish = |block, rotation, value: i32| -> std::io::Result<()> {
            let mut config = vec![1];
            config.extend_from_slice(&value.to_be_bytes());
            let payload = crate::network::wire::encode_construct_finish_for_unit(
                BuilderRef::None,
                pos,
                block,
                rotation,
                0,
                &config,
            )?;
            frames.push(frame_generated_packet(
                CONSTRUCT_FINISH_PACKET_ID,
                &payload,
                false,
            )?);
            Ok(())
        };
        let color = i32::from_be_bytes([raw[2], raw[3], raw[4], raw[5]]);
        if floor_at_tile(world, x, y) == 159 {
            finish(159, 0, color)?;
        } else if effective_block(world, pos) == 160 {
            finish(160, 0, color)?;
        }
        let overlay = overlay_at_tile(world, x, y);
        match overlay {
            161 | 162 => finish(overlay, raw[1] >> 6, i32::from(raw[1] & 63))?,
            163 | 164 => finish(overlay, 0, i32::from(raw[1]))?,
            _ => {}
        }
    }
    Ok(())
}

/// Replay only mutations since this connection's map was serialized. In
/// particular, a second ConstructFinish on an unchanged building discards
/// the inventory, progress and custom data already read from the map.
fn tile_frames(world: &DynamicWorld, before: Option<&StreamMap>) -> std::io::Result<Vec<Vec<u8>>> {
    use crate::network::buildings::construction::is_construct_block;
    use crate::network::wire::calls;
    let mut frames = Vec::new();
    let mut snapshot: Vec<_> = world
        .tiles
        .iter()
        .map(|tile| tile.value().clone())
        .collect();
    snapshot.sort_unstable_by_key(|tile| tile.position);
    let mut removed = std::collections::BTreeSet::new();
    let mut changed = std::collections::BTreeSet::new();
    let now = TerrainEdits::capture(&world.game_state);
    if let Some(before) = before {
        for (&pos, old) in &before.buildings {
            let current = snapshot
                .binary_search_by_key(&pos, |t| t.position)
                .ok()
                .map(|i| &snapshot[i]);
            if !current.is_some_and(|t| old.matches(t))
                && !world
                    .pending_builds
                    .get(&pos)
                    .is_some_and(|p| old.target == Some(p.block))
            {
                removed.insert(pos);
            }
        }
        // Reconcile edits in either direction, including a checkpoint
        // restored while the client was reading its stream.
        changed_cells(&before.terrain.floors, &now.floors, &mut changed);
        changed_cells(&before.terrain.overlays, &now.overlays, &mut changed);
        for &pos in &changed {
            let (x, y) = (pos >> 16, i32::from(pos as i16));
            frames.push(calls::encode_set_floor_frame(
                pos,
                crate::network::combat::floor_at_tile(world, x, y),
                crate::network::combat::overlay_at_tile(world, x, y),
            )?);
        }
        changed_cells(&before.terrain.data, &now.data, &mut changed);
    } else {
        changed.extend(now.data.iter().map(|v| v.0));
        removed.extend(snapshot.iter().filter(|t| t.block == 0).map(|t| t.position));
    }
    for pos in removed {
        frames.push(frame_generated_packet(
            REMOVE_TILE_PACKET_ID,
            &pos.to_be_bytes(),
            false,
        )?);
    }
    let mut health = Vec::new();
    for t in snapshot.into_iter().filter(|t| t.block != 0) {
        let prior = before.and_then(|b| b.buildings.get(&t.position));
        let same = prior.filter(|s| s.matches(&t));
        let actual = dynamic_tile_health(&t);
        if before.is_some()
            && crate::game::content::block_stats(t.block).has_building
            && same.map_or_else(|| crate::game::content::block_health(t.block), |s| s.health)
                != actual
        {
            health.push((t.position, actual));
        }
        if let Some(old) = same {
            if old.config != t.config && !t.config.is_empty() && !is_construct_block(t.block) {
                frames.push(crate::network::wire::encode_tile_config_broadcast(
                    -1, t.position, &t.config,
                )?);
            }
            continue;
        }
        if is_construct_block(t.block) && world.pending_builds.contains_key(&t.position) {
            continue;
        }
        if is_construct_block(t.block) || !crate::game::content::block_stats(t.block).has_building {
            if t.block == 160 {
                changed.insert(t.position);
            }
            frames.push(calls::encode_set_tile_frame(
                t.position,
                t.block,
                t.team,
                i32::from(t.rotation),
            )?);
        } else {
            let payload = crate::network::wire::encode_construct_finish_for_unit(
                -1, t.position, t.block, t.rotation, t.team, &t.config,
            )?;
            frames.push(frame_generated_packet(
                CONSTRUCT_FINISH_PACKET_ID,
                &payload,
                false,
            )?);
        }
    }
    terrain_frames(world, &now, &changed, &mut frames)?;
    for chunk in health.chunks(1024) {
        frames.push(encode_build_health_update_frame(chunk)?);
    }
    Ok(frames)
}

pub async fn replay_dynamic_tiles(
    writer: &mut OwnedWriteHalf,
    world: &DynamicWorld,
) -> std::io::Result<()> {
    for frame in tile_frames(world, None)? {
        writer.write_all(&frame).await?;
    }
    Ok(())
}

pub(super) async fn reconcile_tiles(
    writer: &mut OwnedWriteHalf,
    world: &DynamicWorld,
    before: Option<&StreamMap>,
) -> std::io::Result<()> {
    for frame in tile_frames(world, before)? {
        writer.write_all(&frame).await?;
    }
    pending_since(writer, &world.pending_builds, before).await
}

pub async fn replay_pending_builds(
    writer: &mut OwnedWriteHalf,
    pending_builds: &DashMap<i32, PendingBuild>,
) -> std::io::Result<()> {
    pending_since(writer, pending_builds, None).await
}

async fn pending_since(
    writer: &mut OwnedWriteHalf,
    pending_builds: &DashMap<i32, PendingBuild>,
    before: Option<&StreamMap>,
) -> std::io::Result<()> {
    let mut snapshot: Vec<_> = pending_builds
        .iter()
        .filter(|p| {
            !before
                .and_then(|b| b.buildings.get(&p.position))
                .is_some_and(|old| {
                    old.target == Some(p.block) && old.team == p.team && old.rotation == p.rotation
                })
        })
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
                crate::network::buildings::construction::session_builder_ref(&p.builder),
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

    #[test]
    fn connect_confirmation_reconciles_only_changes_since_the_map_was_sent() {
        use crate::network::buildings::construction::replacement;
        let world = crate::network::wire::bootstrap::fresh_world_from_template(
            &crate::state::game_state::GameState::new(),
            crate::engine::world_stream::embedded_map_template().unwrap(),
            "drop".to_owned(),
            std::env::temp_dir().join("stream-delta.json"),
        )
        .unwrap();
        let pos = (17 << 16) | 19;
        let vault = crate::game::block_names::block_id_from_name("vault").unwrap();
        replacement::set_block(&world, pos, vault, 1, 0);
        {
            let mut b = world.tiles.get_mut(&pos).unwrap();
            b.health = 110.;
            b.inventory = vec![(0, 15)];
        }
        let sent = project_world(&world).unwrap();
        let expected = crate::engine::world_stream::inspect_map(&sent.template).unwrap();
        let store = expected
            .buildings
            .iter()
            .find(|b| b.position == pos)
            .unwrap();
        assert_eq!(store.inventory, [(0, 15)]);
        assert_eq!(store.health, 110.);
        let frames = || tile_frames(&world, Some(&sent.map)).unwrap();
        let ids = || frames().iter().map(|frame| frame[2]).collect::<Vec<_>>();
        assert!(frames().is_empty());
        world.tiles.get_mut(&pos).unwrap().inventory.push((1, 20));
        assert!(
            frames().is_empty(),
            "modules are refreshed by BlockSnapshot"
        );
        world.tiles.get_mut(&pos).unwrap().health = 75.;
        assert_eq!(ids(), [BUILD_HEALTH_UPDATE_PACKET_ID]);
        world.tiles.get_mut(&pos).unwrap().health = 110.;
        world.game_state.extras.floor_overrides.insert(0, 33);
        world.game_state.extras.overlay_overrides.insert(0, 0);
        assert_eq!(ids(), [SET_FLOOR_PACKET_ID]);
        replacement::set_block(&world, pos, 0, 0, 0);
        assert_eq!(ids(), [SET_FLOOR_PACKET_ID, REMOVE_TILE_PACKET_ID]);
        replacement::set_block(&world, pos, vault, 1, 0);
        assert_eq!(
            ids(),
            [
                SET_FLOOR_PACKET_ID,
                REMOVE_TILE_PACKET_ID,
                CONSTRUCT_FINISH_PACKET_ID
            ]
        );
        let resync = project_world(&world).unwrap();
        assert!(tile_frames(&world, Some(&resync.map)).unwrap().is_empty());
        world.game_state.extras.floor_overrides.clear();
        world.game_state.extras.overlay_overrides.clear();
        let rollback = tile_frames(&world, Some(&resync.map)).unwrap();
        assert_eq!(rollback.len(), 1);
        assert_eq!(rollback[0][2], SET_FLOOR_PACKET_ID);
    }

    #[test]
    fn editor_color_and_overlay_config_reach_a_player_confirming_an_older_stream() {
        use crate::network::buildings::construction::{replacement, terrain};
        let world = crate::network::wire::bootstrap::fresh_world_from_template(
            &crate::state::game_state::GameState::new(),
            crate::engine::world_stream::embedded_map_template().unwrap(),
            "drop".to_owned(),
            std::path::PathBuf::from("target/stream-color.json"),
        )
        .unwrap();
        let pos = (17 << 16) | 19;
        let sent = project_world(&world).unwrap();
        terrain::floor(&world, pos, 159);
        terrain::overlay(&world, pos, 161);
        replacement::set_block(&world, pos, 160, 1, 0);
        let data = &world.game_state.extras.terrain_data;
        data.insert(pos, [0, 0xcd, 1, 2, 3, 4]);
        let frames = tile_frames(&world, Some(&sent.map)).unwrap();
        let (layers, configs) = frames.split_at(frames.len() - 2);
        assert_eq!(layers.first().unwrap()[2], SET_FLOOR_PACKET_ID);
        assert_eq!(layers.last().unwrap()[2], SET_TILE_PACKET_ID);
        for (packet, (block, rot, value)) in
            configs.iter().zip([(159, 0, 0x0102_0304i32), (161, 3, 13)])
        {
            let mut config = vec![1];
            config.extend_from_slice(&value.to_be_bytes());
            let expected = crate::network::wire::encode_construct_finish_for_unit(
                BuilderRef::None,
                pos,
                block,
                rot,
                0,
                &config,
            )
            .unwrap();
            assert_eq!(
                packet,
                &frame_generated_packet(CONSTRUCT_FINISH_PACKET_ID, &expected, false).unwrap()
            );
        }
        let current = project_world(&world).unwrap();
        assert!(tile_frames(&world, Some(&current.map)).unwrap().is_empty());
        data.insert(pos, [0, 0x12, 0, 0, 0, 0]);
        let changed = tile_frames(&world, Some(&current.map)).unwrap();
        assert_eq!(changed.len(), 2);
        assert!(changed
            .iter()
            .all(|frame| frame[2] == CONSTRUCT_FINISH_PACKET_ID));
    }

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
