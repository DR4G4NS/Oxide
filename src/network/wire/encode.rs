//! Block/state/entity snapshot and unit-spawn/plan wire encoders. The
//! listener adapter re-exports these through crate::network::listener::*.

use crate::network::codec::{write_tcp_packet, Writes};
use crate::network::decoders::BuildPlan;
use crate::network::economy::*;
use crate::network::protocol::*;
use crate::network::units::*;
use crate::network::world::*;

use crate::network::buildings::plans::assist_visual_plan;
use crate::network::buildings::snapshot::{
    encode_dynamic_tile_sync, encode_factory_snapshot_tiles, is_batch_snapshot_supported,
    is_block_snapshot_supported, is_core_block,
};
use crate::network::economy::spec::storage_capacity;
use crate::network::units::controller::{controlling_session_for_unit, valid_item_stack};
use crate::network::wire::persistence::outbound_typeio_object;
use crate::network::wire::transfer::enemy_weapon_mount_count;
use crate::network::wire::transfer::nearest_opposing_unit;

use std::io::{Error, ErrorKind};
use std::sync::atomic::Ordering;

use crate::state::game_state::GameState;

pub(crate) fn encode_block_snapshots(
    world: &DynamicWorld,
    power: &std::collections::HashMap<i32, f32>,
) -> std::io::Result<Vec<Vec<u8>>> {
    encode_block_snapshots_with_threshold(
        world,
        power,
        crate::network::parallel::SNAPSHOT_PARALLEL_THRESHOLD,
    )
    .map(|(frames, _)| frames)
}

pub(crate) fn encode_block_snapshots_with_threshold(
    world: &DynamicWorld,
    power: &std::collections::HashMap<i32, f32>,
    parallel_threshold: usize,
) -> std::io::Result<(Vec<Vec<u8>>, crate::network::parallel::ParallelExecution)> {
    use crate::network::codec::{write_tcp_packet, Writes};
    use crate::network::decoders::BuildPlan;

    let breaking_origins: std::collections::HashSet<i32> = world
        .pending_breaks
        .iter()
        .flat_map(|pending| pending.occupied.clone().into_iter())
        .collect();
    let mut tiles: Vec<_> = world
        .tiles
        .iter()
        .filter(|tile| {
            is_batch_snapshot_supported(tile.block)
                && (!breaking_origins.contains(&tile.position)
                    || crate::network::buildings::construction::is_construct_block(tile.block))
        })
        .map(|tile| tile.value().clone())
        .collect();
    tiles.sort_unstable_by_key(|tile| tile.position);

    // Snapshot DashMap values before entering Rayon. Codecs that need live
    // topology/targets remain sequential; all other codecs receive only an
    // owned DynamicTile clone plus the immutable power HashMap, so no DashMap
    // guard or world lock crosses into the worker pool.
    let mut encoded: Vec<Option<std::io::Result<Vec<u8>>>> =
        std::iter::repeat_with(|| None).take(tiles.len()).collect();
    let mut parallel_indexes = Vec::new();
    for (index, tile) in tiles.iter().enumerate() {
        if block_snapshot_requires_world(tile.block) {
            encoded[index] = Some(encode_block_snapshot_entry(tile, power, Some(world)));
        } else {
            parallel_indexes.push(index);
        }
    }
    let mapped =
        crate::network::parallel::map_ordered(&parallel_indexes, parallel_threshold, |index| {
            encode_block_snapshot_entry(&tiles[*index], power, None)
        });
    let execution = mapped.execution;
    for (index, entry) in parallel_indexes.into_iter().zip(mapped.values) {
        encoded[index] = Some(entry);
    }
    let mut entries: Vec<Vec<u8>> = encoded
        .into_iter()
        .map(|entry| {
            entry
                .ok_or_else(|| Error::other("missing encoded block snapshot entry"))
                .and_then(|entry| entry)
        })
        .collect::<std::io::Result<_>>()?;

    // The live ConstructBlock above carries every refund accumulator.
    // A break awaiting its first update still needs a matching snapshot.
    let cost_mult = world.wave_rules.read().build_cost_multiplier.max(0.0);
    let mut breaks: Vec<_> = world
        .pending_breaks
        .iter()
        .map(|pending| pending.value().clone())
        .collect();
    breaks.sort_unstable_by_key(|pending| pending.position);
    for pending in breaks {
        if world
            .tiles
            .get(&pending.position)
            .is_some_and(|t| crate::network::buildings::construction::is_construct_block(t.block))
        {
            continue;
        }
        let rotation = world
            .tiles
            .get(&pending.position)
            .map(|tile| tile.rotation)
            .unwrap_or(0);
        let total =
            (crate::game::content::block_build_time(pending.block) * cost_mult / 0.5).max(1.0);
        let progress = (pending.remaining_ticks / total).clamp(0.0, 1.0);
        let mut entry = Vec::new();
        let size = crate::game::content::block_size(pending.block).clamp(1, 16);
        let construct_block = 4 + i16::from(size);
        entry.write_i(pending.position)?;
        entry.write_s(construct_block)?;
        entry.write_f(crate::game::content::block_health(construct_block).max(1.0))?;
        entry.write_b((rotation % 4) | 128)?;
        entry.write_b(pending.team)?;
        entry.write_b(3)?;
        entry.write_b(1)?;
        entry.write_b(8)?;
        entry.write_b(255)?;
        entry.write_b(255)?;
        entry.write_f(progress)?;
        entry.write_s(pending.block)?;
        entry.write_s(pending.block)?;
        let requirements = crate::game::content::block_requirements(pending.block);
        if requirements.is_empty() {
            entry.write_b(255)?;
        } else {
            entry.write_b(u8::try_from(requirements.len()).unwrap_or(u8::MAX))?;
            let left = (1.0 - progress).max(0.0);
            for (_item, amount) in requirements {
                let items_left = (*amount as f32 * cost_mult * left).round().max(0.0) as i32;
                entry.write_f(0.0)?;
                entry.write_f(0.0)?;
                entry.write_i(items_left)?;
            }
        }
        entries.push(entry);
    }

    Ok((batch_block_snapshot_entries(&entries)?, execution))
}

/// These codecs read topology, team inventories, simulation time or live
/// targets. Keeping them on the caller thread avoids lock contention and makes
/// the Rayon closure a pure transform over captured data.
pub(crate) fn block_snapshot_requires_world(block: i16) -> bool {
    matches!(
        block,
        261 | 262 | 263 | 271 | 293 | 294 | 302..=304 | 377..=383 | 386..=395 | 402 | 403 | 410 | 416
    ) || crate::game::turrets::turret(block).is_some()
        || storage_capacity(block).is_some()
}

pub(crate) fn encode_block_snapshot_entry(
    tile: &DynamicTile,
    power: &std::collections::HashMap<i32, f32>,
    world: Option<&DynamicWorld>,
) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::{write_tcp_packet, Writes};
    use crate::network::decoders::BuildPlan;

    let mut entry = Vec::new();
    entry.write_i(tile.position)?;
    entry.write_s(tile.block)?;
    encode_dynamic_tile_sync(&mut entry, tile, power, world)?;
    Ok(entry)
}

pub(crate) fn batch_block_snapshot_entries(entries: &[Vec<u8>]) -> std::io::Result<Vec<Vec<u8>>> {
    let mut batches: Vec<Vec<u8>> = Vec::new();
    let mut current_count = 0usize;
    let mut current_bytes = 0usize;
    let mut current_data: Vec<u8> = Vec::new();
    // Official NetServer.writeBlockSnapshots cuts a batch once its size
    // exceeds maxSnapshotSize (800 B); the client reads block snapshots
    // sequentially, so an over-large batch (memory banks, processors,
    // payloads) would also exceed the 32 KiB ArcNet frame limit and be
    // silently dropped. Batch by bytes, not by a fixed tile count.
    const MAX_BATCH_BYTES: usize = 800;
    for entry in entries {
        if current_count > 0 && current_bytes + entry.len() > MAX_BATCH_BYTES {
            batches.push(finish_block_snapshot_batch(current_count, &current_data)?);
            current_count = 0;
            current_data.clear();
            current_bytes = 0;
        }
        current_bytes += entry.len();
        current_data.extend_from_slice(entry);
        current_count += 1;
    }
    if current_count > 0 {
        batches.push(finish_block_snapshot_batch(current_count, &current_data)?);
    }
    Ok(batches)
}

/// Frames one completed block-snapshot batch (round 74g: extracted from
/// encode_factory_snapshot_tiles so the single-pass encoder can reuse the
/// exact already-serialized bytes).
pub(crate) fn finish_block_snapshot_batch(amount: usize, data: &[u8]) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::{write_tcp_packet, Writes};
    use crate::network::decoders::BuildPlan;

    let amount = i16::try_from(amount)
        .map_err(|_| Error::new(ErrorKind::InvalidData, "too many block snapshots"))?;
    let data_len = i16::try_from(data.len())
        .map_err(|_| Error::new(ErrorKind::InvalidData, "block snapshot is too large"))?;
    let mut payload = Vec::with_capacity(data.len() + 4);
    payload.write_s(amount)?;
    payload.write_s(data_len)?; // TypeIO.writeBytes
    payload.extend_from_slice(data);
    frame_generated_packet(BLOCK_SNAPSHOT_PACKET_ID, &payload, false)
}

pub(crate) fn encode_construct_block_snapshot(
    position: i32,
    target_block: i16,
    rotation: u8,
    team: u8,
) -> std::io::Result<Vec<u8>> {
    encode_construct_block_snapshot_with_previous(
        position,
        target_block,
        rotation,
        team,
        0,
        0.0,
        1.0,
    )
}

/// `ConstructBuild.write` after `Building.writeBase` (159.7 javap): progress,
/// previous id, current id, then accumulator (`b -1` or per-item f/f/i).
/// A RequestBlockSnapshot that omitted this tail left `current = air`, so
/// BuilderComp dropped the plan (`cb.current != plan.block`) and the Alpha
/// beam stayed on a survival ghost. Deconstruct uses previous = current.
pub(crate) fn encode_construct_block_snapshot_with_progress(
    position: i32,
    target_block: i16,
    previous_block: i16,
    rotation: u8,
    team: u8,
    progress: f32,
    build_cost_multiplier: f32,
) -> std::io::Result<Vec<u8>> {
    encode_construct_block_snapshot_with_previous(
        position,
        target_block,
        rotation,
        team,
        previous_block,
        progress,
        build_cost_multiplier,
    )
}

pub(crate) fn encode_construct_block_snapshot_with_previous(
    position: i32,
    target_block: i16,
    rotation: u8,
    team: u8,
    previous: i16,
    progress: f32,
    build_cost_multiplier: f32,
) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::Writes;

    let size = crate::game::content::block_size(target_block).clamp(1, 16);
    let construct_block = 4 + i16::from(size); // build1..build16 are IDs 5..20.
    let mut data = Vec::new();
    data.write_i(position)?;
    data.write_s(construct_block)?;
    data.write_f(crate::game::content::block_health(construct_block).max(1.0))?;
    data.write_b((rotation % 4) | 128)?;
    data.write_b(team)?;
    data.write_b(3)?;
    data.write_b(1)?;
    // Official moduleBitmask() always sets 1<<3 (8), even without modules.
    data.write_b(8)?;
    data.write_b(255)?;
    data.write_b(255)?;
    data.write_f(progress.clamp(0.0, 1.0))?;
    data.write_s(previous.max(0))?;
    data.write_s(target_block)?;
    let requirements = crate::game::content::block_requirements(target_block);
    if requirements.is_empty() {
        data.write_b(255)?; // -1: null accumulator
    } else {
        data.write_b(u8::try_from(requirements.len()).unwrap_or(u8::MAX))?;
        let left = (1.0 - progress.clamp(0.0, 1.0)).max(0.0);
        for (_item, amount) in requirements {
            let items_left = (*amount as f32 * build_cost_multiplier.max(0.0) * left)
                .round()
                .max(0.0) as i32;
            data.write_f(0.0)?;
            data.write_f(0.0)?;
            data.write_i(items_left)?;
        }
    }
    let mut payload = Vec::with_capacity(data.len() + 4);
    payload.write_s(1)?;
    payload
        .write_s(i16::try_from(data.len()).map_err(|_| {
            Error::new(ErrorKind::InvalidData, "construct snapshot is too large")
        })?)?;
    payload.extend_from_slice(&data);
    frame_generated_packet(BLOCK_SNAPSHOT_PACKET_ID, &payload, false)
}

pub(crate) fn encode_block_snapshot(
    world: &DynamicWorld,
    tile: &DynamicTile,
    power: &std::collections::HashMap<i32, f32>,
) -> std::io::Result<Option<Vec<u8>>> {
    // The individual RequestBlockSnapshot reply covers every existing
    // building, including cores (339-344) that the periodic batch skips.
    if !is_block_snapshot_supported(tile.block) && !is_core_block(tile.block) {
        return Ok(None);
    }
    encode_factory_snapshot_tiles(std::slice::from_ref(tile), power, Some(world)).map(Some)
}

/// Encodes a BlockSnapshotCallPacket payload batch for the given tiles.
/// `pub` so integration tests (tests/snapshot_parity_tests.rs) can verify the
/// official layouts; the server path is unchanged.
pub fn encode_state_snapshot() -> std::io::Result<Vec<u8>> {
    encode_state_snapshot_for(&GameState::new(), None)
}

pub(crate) fn encode_state_snapshot_for(
    state: &GameState,
    world: Option<&DynamicWorld>,
) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::{write_tcp_packet, Writes};
    use crate::network::decoders::BuildPlan;

    let mut payload = Vec::with_capacity(48);
    payload.write_f(*state.wave_time.read())?;
    payload.write_i(state.wave.load(Ordering::Relaxed) as i32)?;
    payload.write_i(state.enemies_count.load(Ordering::Relaxed) as i32)?;
    payload.write_bool(state.is_paused.load(Ordering::Relaxed))?;
    payload.write_bool(state.game_over.load(Ordering::Relaxed))?;
    payload.write_i(state.extras.campaign.lock().seconds)?;
    payload.write_b(state.server_tps.load(Ordering::Relaxed))?;
    let (seed0, seed1) = state.extras.rand_seeds();
    payload.write_l(seed0)?;
    payload.write_l(seed1)?;
    // coreData mirrors `StateSnapshotCallPacket` (158.1): b teamCount, then
    // per team `b team` + an ItemModule (official `NetServer.writeStateSnapshot`:
    // `dataStream.writeByte(activeTeams); for(TeamData data : teams.present)
    // { writeByte(data.team.id); data.cores.first().items.write(...); }`).
    // Each team reports ITS OWN core inventory — team 1 is the legacy
    // `GameState.core_items`, PvP teams their `team_items` entry.
    let active_teams = state_snapshot_teams(state, world);
    let mut core_data = Vec::with_capacity(4 + active_teams.len() * 8);
    core_data.write_b(u8::try_from(active_teams.len()).map_err(Error::other)?)?;
    for team in active_teams {
        core_data.write_b(team)?;
        let team_items = crate::network::economy::inventory::items_for_owner(state, team);
        let team_present = team_items.iter().filter(|amount| **amount > 0).count();
        core_data.write_s(i16::try_from(team_present).map_err(Error::other)?)?;
        for (id, amount) in team_items
            .iter()
            .enumerate()
            .filter(|(_, amount)| **amount > 0)
        {
            core_data.write_s(i16::try_from(id).map_err(Error::other)?)?;
            core_data.write_i(*amount)?;
        }
    }
    payload.write_s(i16::try_from(core_data.len()).map_err(Error::other)?)?;
    payload.extend_from_slice(&core_data);
    Ok(payload)
}

/// Teams reported in the StateSnapshot coreData: team 1 (the map core) plus,
/// in PvP, every team that currently has a connected player (the official
/// `NetServer` writes `state.teams.getActive()` for all core-bearing teams).
pub(crate) fn state_snapshot_teams(_state: &GameState, world: Option<&DynamicWorld>) -> Vec<u8> {
    let Some(world) = world else {
        return vec![1];
    };
    let registered = crate::network::world::registered_core_teams(world);
    // Legacy/custom worlds without an MSAV core have no Teams.active entry;
    // preserve the port's compatibility snapshot using connected teams.
    if registered.is_empty() && !world.strategy.map_has_cores {
        let mut teams = vec![1u8];
        if world.wave_rules.read().pvp {
            teams.extend(world.players.iter().map(|entry| entry.value().team));
        }
        teams.sort_unstable();
        teams.dedup();
        return teams;
    }
    let mut teams: Vec<u8> = registered
        .into_iter()
        .filter(|team| {
            *team != 0
                && crate::network::world::team_core_snapshot(world, *team)
                    .iter()
                    .any(|core| core.health > 0.0)
        })
        .collect();
    if !world.strategy.map_has_cores && !world.wave_rules.read().pvp && teams.is_empty() {
        teams.push(1);
    }
    teams.sort_unstable();
    teams.dedup();
    teams
}

/// Server copy of the Alpha's `BuilderComp.plans` for `writePlansQueueNet`.
/// Live plans keep the order selected by the controlled unit. A server
/// without a client queue may also expose pending scripted construction.
pub(crate) fn player_builder_plans(
    player: &SessionPlayer,
    world: Option<&DynamicWorld>,
) -> Vec<UnitBuildPlan> {
    let Some(world) = world else {
        return Vec::new();
    };
    if let Some(queue) = world.strategy.player_plans.get(&player.unit_id) {
        return if queue.player == player.id && queue.body == BuilderRef::Unit(player.unit_id) {
            queue.plans.clone()
        } else {
            Vec::new()
        };
    }
    let mut plans: Vec<UnitBuildPlan> = world
        .pending_builds
        .iter()
        .filter(|build| build.builder.id == player.id && build.activity != BuildActivity::Idle)
        .map(|build| UnitBuildPlan {
            breaking: player.active_plans.iter().any(|(breaking, position, _)| {
                *breaking && (*position == build.position || build.occupied.contains(position))
            }) || build.activity == BuildActivity::Deconstruct,
            position: build.position,
            block: build.block,
            rotation: build.rotation,
            config: build.config.clone(),
        })
        .collect();
    for pending in world.pending_breaks.iter() {
        if pending.builder.id != player.id {
            continue;
        }
        plans.push(UnitBuildPlan {
            breaking: true,
            position: pending.position,
            block: pending.block,
            rotation: 0,
            config: Vec::new(),
        });
    }
    plans.sort_by_key(|plan| (plan.breaking, plan.position, plan.block));
    plans
}

pub(crate) fn encode_initial_entity_snapshot(
    player: &SessionPlayer,
    combat: Option<&PlayerCombatState>,
) -> std::io::Result<Vec<u8>> {
    encode_initial_entity_snapshot_in(player, combat, None)
}

/// `UnitEntity.writeSync` writes `TypeIO.writePlansQueueNet` from the
/// server copy of `BuilderComp.plans`. `@SyncLocal` discards that queue
/// for the controlling client; writing `0` still consumes as an empty
/// queue, and if `isLocal()` is false for a tick it would wipe the Alpha's
/// plans so the next ClientSnapshot never BeginPlace.
pub(crate) fn encode_initial_entity_snapshot_in(
    player: &SessionPlayer,
    combat: Option<&PlayerCombatState>,
    world: Option<&DynamicWorld>,
) -> std::io::Result<Vec<u8>> {
    player_for_view(
        player,
        combat,
        world,
        &mut super::visibility::View::default(),
    )
}

/// Player.write and Player.writeSync share the layout except for
/// lastCommand, which is only saved in full world transfers.
pub(crate) fn write_player_body(
    entities: &mut Vec<u8>,
    player: &SessionPlayer,
    team: u8,
    health: f32,
    (world_x, world_y): (f32, f32),
    full: bool,
) -> std::io::Result<()> {
    entities.write_bool(player.admin)?; // admin
    entities.write_bool(player.boosting)?;
    entities.write_i(player.color)?;
    if full {
        entities.write_b(player.last_command.unwrap_or(255))?;
    }
    entities.write_f(player.mouse_x)?;
    entities.write_f(player.mouse_y)?;
    entities.write_typeio_string(Some(&player.name))?;
    entities.write_s(player.selection.block.unwrap_or(-1))?;
    entities.write_i(player.selection.rotation)?;
    entities.write_bool(player.shooting && health > 0.0)?;
    entities.write_b(team)?; // player team
    entities.write_bool(player.selection.typing)?;
    match player.controlled_unit {
        ControlledUnit::Core if health <= 0. => {
            entities.write_b(0)?;
            entities.write_i(0)?;
        }
        ControlledUnit::Core => {
            entities.write_b(2)?;
            entities.write_i(player.unit_id)?;
        }
        ControlledUnit::Standard(unit_id) => {
            entities.write_b(2)?;
            entities.write_i(unit_id)?;
        }
        ControlledUnit::Building(position) => {
            entities.write_b(1)?;
            entities.write_i(position)?;
        }
    }
    entities.write_f(world_x)?;
    entities.write_f(world_y)?;

    Ok(())
}

pub(super) fn player_for_view(
    player: &SessionPlayer,
    combat: Option<&PlayerCombatState>,
    world: Option<&DynamicWorld>,
    viewer: &mut super::visibility::View,
) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::{write_tcp_packet, Writes};
    use crate::network::decoders::BuildPlan;

    // A possessed standard/block unit lives in the normal unit/building
    // snapshot stream. Do not keep emitting the player's old core Alpha: the
    // official server despawns it and Player.writeSync points at the possessed
    // TypeIO unit reference instead.
    let core_controlled = player.controlled_unit == ControlledUnit::Core;
    let world_x = if core_controlled {
        combat.map_or(player.x, |state| state.x)
    } else {
        player.x
    };
    let world_y = if core_controlled {
        combat.map_or(player.y, |state| state.y)
    } else {
        player.y
    };
    let shield = combat.map_or(0.0, |state| state.shield);
    // PvP: the unit and player syncs carry the player's real team
    // (NetServer.assignTeam), not the hardcoded sharded team 1.
    let team = combat.map_or(1, |state| state.team);
    let (core_class_id, core_content_id) = world
        .map(|world| {
            let content = combat.map_or_else(
                || {
                    crate::network::wire::unit_control::player_core_unit_content_id(
                        world, team, world_x, world_y,
                    )
                },
                |c| crate::network::combat::avatar::core_ship_type(world, c),
            );
            core_unit_sync_ids(content)
        })
        .unwrap_or((ALPHA_CLASS_ID, ALPHA_CONTENT_ID));
    let health = combat.map_or_else(
        || {
            crate::game::unit_types::unit_stats(core_content_id)
                .expect("registered core unit")
                .health
        },
        |state| state.health,
    );
    let mut entities = Vec::new();

    // UnitEntityLegacyAlpha/Beta/Gamma share UnitEntity.writeSync (ASTRA C07).
    let send_avatar = core_controlled
        && combat.is_none_or(|s| !s.dead)
        && !viewer.hide_avatar(
            world,
            player,
            team,
            core_content_id,
            (world_x, world_y),
            player.shooting && health > 0.0,
        );
    if send_avatar {
        entities.write_i(player.unit_id)?;
        entities.write_b(core_class_id)?;
        entities.write_b(0)?; // abilities
        let aim = player
            .weapon_aim
            .unwrap_or((player.mouse_x, player.mouse_y));
        entities.write_f(aim.0)?;
        entities.write_f(aim.1)?;
        entities.write_b(0)?; // player controller
        entities.write_i(player.id)?;
        entities.write_f(1.0)?; // elevation
        entities.write_l(combat.map_or(0, |c| c.flag.to_bits() as i64))?;
        entities.write_f(health)?;
        entities.write_bool(player.shooting && health > 0.0)?;
        entities.write_i(player.mining_position.unwrap_or(-1))?;
        write_unit_mounts(
            &mut entities,
            world,
            player.unit_id,
            core_content_id,
            aim,
            player.shooting && health > 0.0,
        )?;
        if core_class_id == PAYLOAD_UNIT_CLASS_ID {
            // PayloadUnit.writeSync carries complete building bodies after the mounts.
            let hold = combat.map_or(&[][..], |state| state.payloads.as_slice());
            entities.write_i(hold.len() as i32)?;
            for carried in hold {
                write_carried_payload(&mut entities, carried)?;
            }
        }
        write_unit_plans_queue(&mut entities, &player_builder_plans(player, world), true)?;
        entities.write_f(player.rotation)?;
        entities.write_f(shield)?;
        entities.write_bool(true)?; // spawned by core
        let (carried_item, carried_amount) =
            valid_item_stack(player.carried_item, player.carried_amount);
        entities.write_s(carried_item)?;
        entities.write_i(carried_amount)?;
        if let Some(state) = combat {
            crate::network::units::unit_fields::write_statuses(
                &mut entities,
                &state.statuses,
                state.status_effect,
                state.status_duration,
            )?;
        } else {
            entities.write_i(0)?;
        }
        entities.write_b(team)?;
        entities.write_s(core_content_id)?;
        entities.write_bool(player.building)?; // updateBuilding (Binding.pauseBuilding / E)
        entities.write_f(player.velocity_x)?; // velocity X
        entities.write_f(player.velocity_y)?; // velocity Y
        entities.write_f(world_x)?;
        entities.write_f(world_y)?;
    }

    // Player / Syncc.writeSync.
    entities.write_i(player.id)?;
    entities.write_b(PLAYER_CLASS_ID)?;
    write_player_body(
        &mut entities,
        player,
        team,
        health,
        (world_x, world_y),
        false,
    )?;

    let data_len = i16::try_from(entities.len())
        .map_err(|_| Error::new(ErrorKind::InvalidData, "entity snapshot is too large"))?;
    let mut payload = Vec::with_capacity(entities.len() + 4);
    payload.write_s(if send_avatar { 2 } else { 1 })?;
    payload.write_s(data_len)?; // TypeIO.writeBytes
    payload.extend_from_slice(&entities);
    Ok(payload)
}

/// Official NetServer.maxSnapshotSize: entity sync data is flushed into
/// separate `entitySnapshot` packets once a batch exceeds 800 bytes (the
/// value is below the UDP safe limit since snapshots are also compressed).
/// Without batching, many concurrent units overflow the i16 data length of
/// `TypeIO.writeBytes` and the connection is dropped.
pub(crate) const ENEMY_SNAPSHOT_BATCH_BYTES: usize =
    crate::network::wire::outbound::MAX_SNAPSHOT_SIZE;

/// Encodes all enemy units as one or more `entitySnapshot` payloads, flushing
/// a new packet every `ENEMY_SNAPSHOT_BATCH_BYTES` like the official
/// `NetServer.writeEntitySnapshotsAll`. Returns an empty vec when no enemies
/// exist.
pub(crate) fn encode_enemy_entity_snapshots(world: &DynamicWorld) -> std::io::Result<Vec<Vec<u8>>> {
    encode_enemy_entity_snapshots_visible_to(world, None)
}

/// Like [`encode_enemy_entity_snapshots`], but when Rules.fog is on, units
/// the viewer team has not revealed are omitted (audit M11).
pub(crate) fn encode_enemy_entity_snapshots_visible_to(
    world: &DynamicWorld,
    viewer_team: Option<u8>,
) -> std::io::Result<Vec<Vec<u8>>> {
    units_for_view(world, &mut super::visibility::View::new(world, viewer_team))
}

pub(super) fn units_for_view(
    world: &DynamicWorld,
    viewer: &mut super::visibility::View,
) -> std::io::Result<Vec<Vec<u8>>> {
    use crate::network::codec::{write_tcp_packet, Writes};
    use crate::network::decoders::BuildPlan;

    let enemies: Vec<_> = world.enemies.iter().map(|entry| entry.clone()).collect();
    // Authoritative puddles (round 73 A2): the official server syncs them in
    // the same entity snapshot stream (classId 13, `Puddle.writeSync` = f
    // amount, s liquid.id, TypeIO.writeTile (i packed pos), f x, f y). Sorted
    // by tile for deterministic batching.
    let puddles: Vec<_> = {
        let mut list: Vec<_> = world
            .puddles
            .puddles
            .iter()
            .map(|entry| (*entry.key(), entry.value().clone()))
            .collect();
        list.sort_unstable_by_key(|(position, _)| *position);
        list
    };
    // Authoritative fires (audit H10): same stream, classId 10,
    // `Fire.writeSync` = f lifetime, TypeIO.writeTile (i packed pos), f time,
    // f x, f y (JAR-verified via javap on the official desktop.jar).
    let fires = world.puddles.fire_snapshot();
    let weather = world.game_state.extras.weather.read().entries.clone();
    if enemies.is_empty() && puddles.is_empty() && fires.is_empty() && weather.is_empty() {
        return Ok(Vec::new());
    }
    let (core_x, core_y) = core_world(world);
    let mut payloads = Vec::new();
    let mut entities = Vec::with_capacity(96);
    let mut batch_count = 0usize;
    for enemy in enemies {
        let controlling_player = controlling_session_for_unit(world, enemy.id);
        if viewer.hide_unit(world, &enemy, controlling_player.as_ref()) {
            continue;
        }
        let mining_position = crate::network::units::mining::active_mine_tile(
            world,
            &enemy,
            controlling_player.as_ref(),
        );
        let (aim_x, aim_y) = if let Some(player) = controlling_player.as_ref() {
            player
                .weapon_aim
                .unwrap_or((player.mouse_x, player.mouse_y))
        } else if let Some(aim) = world
            .game_state
            .extras
            .logic_controls
            .get(&enemy.id)
            .and_then(|c| c.aim)
        {
            world
                .weapon_aims
                .get(&(false, enemy.id))
                .map_or((aim.x, aim.y), |aim| *aim)
        } else if let Some(position) = mining_position {
            (
                (position >> 16) as i16 as f32 * 8.0,
                position as i16 as f32 * 8.0,
            )
        } else if enemy.unit_type == MONO.unit_type {
            // Traveling/depositing mono: MineWeapon.update's non-mining
            // branch points the mount forward along the unit's rotation.
            let rotation = (enemy.rotation - 90.0).to_radians();
            (
                enemy.x + rotation.cos() * 20.0,
                enemy.y + rotation.sin() * 20.0,
            )
        } else if enemy.team == world.wave_rules.read().wave_team {
            (core_x, core_y)
        } else {
            nearest_opposing_unit(world, enemy.team, enemy.x, enemy.y)
                .map(|(_, x, y)| (x, y))
                .unwrap_or((enemy.x, enemy.y))
        };
        entities.write_i(enemy.id)?;
        entities.write_b(enemy.entity_class)?;
        let assist_plan = assist_visual_plan(world, &enemy);
        write_unit_sync(
            &mut entities,
            Some(world),
            &enemy,
            aim_x,
            aim_y,
            mining_position,
            assist_plan.as_ref(),
        )?;
        batch_count += 1;
        if entities.len() > ENEMY_SNAPSHOT_BATCH_BYTES {
            let data_len = i16::try_from(entities.len())
                .map_err(|_| Error::new(ErrorKind::InvalidData, "enemy snapshot is too large"))?;
            let amount = i16::try_from(batch_count)
                .map_err(|_| Error::new(ErrorKind::InvalidData, "too many enemy entities"))?;
            let mut payload = Vec::with_capacity(entities.len() + 4);
            payload.write_s(amount)?;
            payload.write_s(data_len)?;
            payload.extend_from_slice(&entities);
            payloads.push(payload);
            entities.clear();
            batch_count = 0;
        }
    }
    // Puddles ride the same batched stream after the units (official
    // Groups.sync iteration; entity order is irrelevant to the client).
    for (position, puddle) in &puddles {
        let (x, y) = puddle.center;
        entities.write_i(puddle.entity_id)?;
        entities.write_b(PUDDLE_ENTITY_CLASS_ID)?;
        write_puddle_sync(&mut entities, puddle, *position, x, y)?;
        batch_count += 1;
        if entities.len() > ENEMY_SNAPSHOT_BATCH_BYTES {
            let data_len = i16::try_from(entities.len())
                .map_err(|_| Error::new(ErrorKind::InvalidData, "enemy snapshot is too large"))?;
            let amount = i16::try_from(batch_count)
                .map_err(|_| Error::new(ErrorKind::InvalidData, "too many enemy entities"))?;
            let mut payload = Vec::with_capacity(entities.len() + 4);
            payload.write_s(amount)?;
            payload.write_s(data_len)?;
            payload.extend_from_slice(&entities);
            payloads.push(payload);
            entities.clear();
            batch_count = 0;
        }
    }
    for (position, fire) in &fires {
        entities.write_i(fire.entity_id)?;
        entities.write_b(FIRE_ENTITY_CLASS_ID)?;
        write_fire_sync(&mut entities, *position, fire)?;
        batch_count += 1;
        if entities.len() > ENEMY_SNAPSHOT_BATCH_BYTES {
            let data_len = i16::try_from(entities.len())
                .map_err(|_| Error::new(ErrorKind::InvalidData, "enemy snapshot is too large"))?;
            let amount = i16::try_from(batch_count)
                .map_err(|_| Error::new(ErrorKind::InvalidData, "too many enemy entities"))?;
            let mut payload = Vec::with_capacity(entities.len() + 4);
            payload.write_s(amount)?;
            payload.write_s(data_len)?;
            payload.extend_from_slice(&entities);
            payloads.push(payload);
            entities.clear();
            batch_count = 0;
        }
    }
    for entry in &weather {
        entities.write_i(entry.entity_id)?;
        entities.write_b(super::weather::CLASS_ID)?;
        super::weather::write_sync(&mut entities, entry)?;
        batch_count += 1;
        if entities.len() > ENEMY_SNAPSHOT_BATCH_BYTES {
            let data_len = i16::try_from(entities.len())
                .map_err(|_| Error::new(ErrorKind::InvalidData, "enemy snapshot is too large"))?;
            let amount = i16::try_from(batch_count)
                .map_err(|_| Error::new(ErrorKind::InvalidData, "too many enemy entities"))?;
            let mut payload = Vec::with_capacity(entities.len() + 4);
            payload.write_s(amount)?;
            payload.write_s(data_len)?;
            payload.extend_from_slice(&entities);
            payloads.push(payload);
            entities.clear();
            batch_count = 0;
        }
    }
    if batch_count > 0 {
        let data_len = i16::try_from(entities.len())
            .map_err(|_| Error::new(ErrorKind::InvalidData, "enemy snapshot is too large"))?;
        let amount = i16::try_from(batch_count)
            .map_err(|_| Error::new(ErrorKind::InvalidData, "too many enemy entities"))?;
        let mut payload = Vec::with_capacity(entities.len() + 4);
        payload.write_s(amount)?;
        payload.write_s(data_len)?;
        payload.extend_from_slice(&entities);
        payloads.push(payload);
    }
    Ok(payloads)
}

/// `mindustry.gen.Puddle.classId()` in desktop.jar 158.1 (EntityMapping
/// idMap index 13, verified with a live JVM probe).
pub(crate) const PUDDLE_ENTITY_CLASS_ID: u8 = 13;
/// `mindustry.gen.Fire` entity class id (compat/159.7/entities.json).
pub(crate) const FIRE_ENTITY_CLASS_ID: u8 = 10;

/// Fire.writeSync is also the payload of Fire.write after the revision.
pub(crate) fn write_fire_sync(
    output: &mut Vec<u8>,
    position: i32,
    fire: &crate::network::buildings::puddles::FireState,
) -> std::io::Result<()> {
    use crate::network::codec::Writes;
    output.write_f(fire.lifetime)?;
    output.write_i(position)?;
    output.write_f(fire.time)?;
    output.write_f(fire.center.0)?;
    output.write_f(fire.center.1)
}

/// Official `Puddle.writeSync(Writes)` (158.1): `f amount, s liquid.id
/// (null = -1), TypeIO.writeTile (i packed pos), f x, f y`.
pub(crate) fn write_puddle_sync(
    output: &mut Vec<u8>,
    puddle: &crate::network::buildings::puddles::PuddleState,
    position: i32,
    x: f32,
    y: f32,
) -> std::io::Result<()> {
    use crate::network::codec::{write_tcp_packet, Writes};
    use crate::network::decoders::BuildPlan;
    output.write_f(puddle.amount)?;
    output.write_s(puddle.liquid)?;
    output.write_i(position)?;
    output.write_f(x)?;
    output.write_f(y)?;
    Ok(())
}

/// WaveSpawner.spawnEffect carries world coordinates and the short TypeIO
/// UnitType reference. The full unit state follows through the normal sync.
pub(crate) fn encode_spawn_effect(unit: &EnemyUnit) -> std::io::Result<Vec<u8>> {
    let mut payload = Vec::with_capacity(14);
    payload.write_f(unit.x)?;
    payload.write_f(unit.y)?;
    payload.write_f(unit.rotation)?;
    payload.write_s(unit.unit_type)?;
    frame_generated_packet(SPAWN_EFFECT_PACKET_ID, &payload, false)
}

pub(crate) fn encode_unit_spawn_payload(
    world: &DynamicWorld,
    unit: &EnemyUnit,
) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::{write_tcp_packet, Writes};
    use crate::network::decoders::BuildPlan;

    let (core_x, core_y) = core_world_for_team(world, world.wave_rules.read().default_team);
    let (aim_x, aim_y) = if unit.team == world.wave_rules.read().wave_team {
        (core_x, core_y)
    } else {
        nearest_opposing_unit(world, unit.team, unit.x, unit.y)
            .map(|(_, x, y)| (x, y))
            .unwrap_or((unit.x, unit.y))
    };
    let mut payload = Vec::with_capacity(100);
    payload.write_i(unit.id)?;
    payload.write_b(unit.entity_class)?;
    write_unit_sync(&mut payload, Some(world), unit, aim_x, aim_y, None, None)?;
    Ok(payload)
}

pub(crate) fn write_unit_plans_queue(
    output: &mut Vec<u8>,
    plans: &[crate::network::world::UnitBuildPlan],
    network: bool,
) -> std::io::Result<()> {
    use crate::network::codec::{write_tcp_packet, Writes};
    use crate::network::decoders::BuildPlan;
    let used = if network {
        max_synced_plans(plans)
    } else {
        plans.len()
    };
    output.write_i(i32::try_from(used).unwrap_or(i32::MAX))?;
    for plan in plans.iter().take(used) {
        output.write_b(u8::from(plan.breaking))?;
        output.write_i(plan.position)?;
        if !plan.breaking {
            output.write_s(plan.block)?;
            output.write_b(plan.rotation)?;
            output.write_b(1)?;
            output.extend_from_slice(&outbound_typeio_object(&plan.config));
        }
    }
    Ok(())
}

use crate::network::world::*;

use super::*;

pub(crate) fn frame_generated_packet(
    packet_id: u8,
    payload: &[u8],
    compress: bool,
) -> std::io::Result<Vec<u8>> {
    let _ = compress;
    let mut frame = Vec::new();
    write_tcp_packet(
        &mut frame,
        packet_id,
        payload,
        crate::network::codec::should_lz4_compress(packet_id, payload.len()),
    )?;
    Ok(frame)
}

// ---------------------------------------------------------------------------
// UI/notification family (audit H14). Wire layouts javap-verified against the
// official 159.7 desktop.jar generated Call packets:
//   Announce (7):        writeString(message)
//   InfoMessage (54):    writeString(message)
//   InfoToast (59):      writeString(message), f duration
// ---------------------------------------------------------------------------

pub(crate) const ANNOUNCE_PACKET_ID: u8 = 8;
pub(crate) const INFO_MESSAGE_PACKET_ID: u8 = 59;
pub(crate) const INFO_TOAST_PACKET_ID: u8 = 64;

pub(crate) fn encode_announce_frame(message: &str) -> std::io::Result<Vec<u8>> {
    let mut payload = Vec::new();
    payload.write_typeio_string(Some(message))?;
    frame_generated_packet(ANNOUNCE_PACKET_ID, &payload, false)
}

pub(crate) fn encode_info_message_frame(message: &str) -> std::io::Result<Vec<u8>> {
    let mut payload = Vec::new();
    payload.write_typeio_string(Some(message))?;
    frame_generated_packet(INFO_MESSAGE_PACKET_ID, &payload, false)
}

pub(crate) fn player_message_frame(
    formatted: &str,
    raw: Option<&str>,
    sender_id: Option<i32>,
) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::Writes;
    let mut payload = Vec::new();
    payload.write_typeio_string(Some(formatted))?;
    payload.write_typeio_string(raw)?;
    payload.write_i(sender_id.unwrap_or(-1))?;
    frame_generated_packet(SEND_MESSAGE_2_PACKET_ID, &payload, false)
}

pub(crate) fn encode_info_toast_frame(message: &str, duration: f32) -> std::io::Result<Vec<u8>> {
    let mut payload = Vec::new();
    payload.write_typeio_string(Some(message))?;
    payload.write_f(duration)?;
    frame_generated_packet(INFO_TOAST_PACKET_ID, &payload, false)
}

/// The two building spawn calls use the same TypeIO tile and unit fields
/// and distinct reliable packet IDs.
fn building_spawn(packet: u8, position: i32, unit_id: i32) -> std::io::Result<Vec<u8>> {
    let mut payload = Vec::with_capacity(8);
    payload.write_i(position)?;
    payload.write_i(unit_id)?;
    frame_generated_packet(packet, &payload, false)
}

pub(crate) fn encode_unit_tether_block_spawned_frame(
    position: i32,
    unit_id: i32,
) -> std::io::Result<Vec<u8>> {
    building_spawn(UNIT_TETHER_BLOCK_SPAWNED_PACKET_ID, position, unit_id)
}

pub(crate) fn encode_assembler_unit_spawned_frame(position: i32) -> std::io::Result<Vec<u8>> {
    frame_generated_packet(
        ASSEMBLER_UNIT_SPAWNED_PACKET_ID,
        &position.to_be_bytes(),
        false,
    )
}

pub(crate) fn encode_assembler_drone_spawned_frame(
    position: i32,
    unit_id: i32,
) -> std::io::Result<Vec<u8>> {
    building_spawn(ASSEMBLER_DRONE_SPAWNED_PACKET_ID, position, unit_id)
}

/// `AutoDoorToggleCallPacket` (id 10): TypeIO.writeTile (packed i32) + bool open.
pub(crate) fn encode_auto_door_toggle_frame(position: i32, open: bool) -> std::io::Result<Vec<u8>> {
    let mut payload = Vec::with_capacity(5);
    payload.write_i(position)?;
    payload.write_bool(open)?;
    frame_generated_packet(AUTO_DOOR_TOGGLE_PACKET_ID, &payload, false)
}

/// `SetRulesCallPacket` (id 119): i32 length + UTF-8 Rules JSON.
pub(crate) fn encode_set_rules_frame(rules_json: &str) -> std::io::Result<Vec<u8>> {
    let mut payload = Vec::new();
    let bytes = rules_json.as_bytes();
    let len = i32::try_from(bytes.len()).map_err(|_| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "rules payload too large")
    })?;
    payload.write_i(len)?;
    payload.extend_from_slice(bytes);
    frame_generated_packet(SET_RULES_PACKET_ID, &payload, false)
}

/// Encodes the reliable/unreliable `DebugStatusClient` calls sent in response
/// to `RequestDebugStatus`. `DebugStatusClientCallPacket.write` always emits
/// three ints: flags, the last client snapshot acknowledged by the server, and
/// `snapshotsSent` (which defaults to zero in NetServer's request path).
pub(crate) fn encode_debug_status_client(
    packet_id: u8,
    flags: i32,
    last_client_snapshot: i32,
) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::{write_tcp_packet, Writes};
    use crate::network::decoders::BuildPlan;

    if !matches!(
        packet_id,
        DEBUG_STATUS_CLIENT_PACKET_ID | DEBUG_STATUS_CLIENT_UNRELIABLE_PACKET_ID
    ) {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "invalid debug status packet id",
        ));
    }
    let mut payload = Vec::with_capacity(12);
    payload.write_i(flags)?;
    payload.write_i(last_client_snapshot)?;
    payload.write_i(0)?; // snapshotsSent: NetServer does not populate it.
    frame_generated_packet(packet_id, &payload, false)
}

/// Queue a building health sample. Later samples for the same tile replace
/// earlier ones so N hits inside `HEALTH_SYNC_INTERVAL` become one RPC.
pub(crate) fn coalesce_build_health(
    pending: &mut std::collections::HashMap<i32, f32>,
    position: i32,
    health: f32,
) {
    pending.insert(position, health);
}

pub(crate) fn take_coalesced_build_health(
    pending: &mut std::collections::HashMap<i32, f32>,
) -> Vec<(i32, f32)> {
    let mut updates: Vec<_> = pending.drain().collect();
    updates.sort_unstable_by_key(|(position, _)| *position);
    updates
}

pub(crate) fn encode_build_health_update_frame(updates: &[(i32, f32)]) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::{write_tcp_packet, Writes};
    use crate::network::decoders::BuildPlan;

    let value_count = updates
        .len()
        .checked_mul(2)
        .and_then(|count| i32::try_from(count).ok())
        .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "too many building health updates"))?;
    let mut payload = Vec::with_capacity(4 + updates.len() * 8);
    payload.write_i(value_count)?;
    for (position, health) in updates {
        payload.write_i(*position)?;
        payload.write_i(health.to_bits() as i32)?;
    }
    frame_generated_packet(BUILD_HEALTH_UPDATE_PACKET_ID, &payload, false)
}

pub(crate) fn encode_build_destroyed_frame(position: i32) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::{write_tcp_packet, Writes};
    use crate::network::decoders::BuildPlan;

    let mut payload = Vec::with_capacity(4);
    payload.write_i(position)?;
    frame_generated_packet(BUILD_DESTROYED_PACKET_ID, &payload, false)
}

pub(crate) fn encode_player_disconnect_frames(
    player: &SessionPlayer,
    world: &DynamicWorld,
) -> std::io::Result<Vec<Vec<u8>>> {
    let mut frames = vec![frame_generated_packet(
        PLAYER_DISCONNECT_PACKET_ID,
        &player.id.to_be_bytes(),
        false,
    )?];
    // NetServer.onDisconnect only despawns the live, core-spawned unit.
    // Possession already retired that unit. The reserved ID can outlive it.
    if player.controlled_unit == ControlledUnit::Core
        && world
            .players
            .get(&player.unit_id)
            .is_some_and(|state| state.player_id == player.id && !state.dead && state.health > 0.)
    {
        frames.push(super::unit_control::encode_unit_despawn_frame(
            player,
            ControlledUnit::Core,
        )?);
    }
    Ok(frames)
}

/// Official `TypeIO.getMaxPlans`: cap 20, stop early when config bytes > 500.
pub(crate) fn max_synced_plans(plans: &[crate::network::world::UnitBuildPlan]) -> usize {
    let mut used = plans.len().min(20);
    let mut total = 0usize;
    for (index, plan) in plans.iter().take(used).enumerate() {
        total += plan.config.len();
        if total > 500 {
            used = index + 1;
            break;
        }
    }
    used
}

/// TypeIO.writeMounts is a byte count followed by the trigger/rotation
/// bits and two aim coordinates for every initialized mount.
pub(crate) fn write_unit_mounts(
    output: &mut Vec<u8>,
    world: Option<&DynamicWorld>,
    id: i32,
    kind: i16,
    aim: (f32, f32),
    attacking: bool,
) -> std::io::Result<()> {
    let count = enemy_weapon_mount_count(kind);
    output.write_b(count)?;
    let state = world
        .and_then(|w| w.game_state.extras.weapons.get(&id))
        .filter(|s| s.kind == kind);
    for i in 0..count {
        let (flags, point) = state
            .as_ref()
            .and_then(|s| s.mounts.get(usize::from(i)))
            .map_or((if attacking { 3 } else { 0 }, aim), |m| {
                (
                    u8::from(m.command.shoot) | (u8::from(m.command.rotate) << 1),
                    m.command.aim,
                )
            });
        output.write_b(flags)?;
        output.write_f(point.0)?;
        output.write_f(point.1)?;
    }
    Ok(())
}

pub(crate) fn write_unit_sync(
    output: &mut Vec<u8>,
    world: Option<&DynamicWorld>,
    unit: &EnemyUnit,
    aim_x: f32,
    aim_y: f32,
    mining_position: Option<i32>,
    build_plan: Option<&BuildPlan>,
) -> std::io::Result<()> {
    use crate::network::codec::{write_tcp_packet, Writes};
    use crate::network::decoders::BuildPlan;

    // Replication must not pick a new target independently of the
    // controller. A repair bolt can remain aimed at a just-healed wall.
    let command_state = world
        .filter(|world| {
            controlling_session_for_unit(world, unit.id).is_none()
                && !crate::network::units::unit_bound_to_logic(world, unit.id)
                && crate::network::units::unit_uses_command_ai(Some(world), unit)
        })
        .and_then(|world| {
            let firing = world
                .game_state
                .extras
                .weapons
                .get(&unit.id)
                .filter(|w| w.kind == unit.unit_type)
                .map(|w| w.mounts.iter().any(|m| m.command.shoot))?;
            let point = world
                .weapon_aims
                .get(&(false, unit.id))
                .map_or((0., 0.), |p| *p);
            Some((point, firing))
        });
    let (aim_x, aim_y) = command_state.map_or((aim_x, aim_y), |s| s.0);
    let timed_kill_lifetime = if unit.entity_class == 39 {
        // Network and save codecs carry lifetime and elapsed time.
        crate::game::unit_types::unit_missile_lifetime(unit.unit_type).unwrap_or(102.0)
    } else {
        0.0
    };
    crate::network::units::unit_fields::write_abilities(output, unit)?;
    output.write_f(aim_x)?;
    output.write_f(aim_y)?;
    if matches!(unit.entity_class, 36 | 49) {
        output.write_i(crate::network::units::tether::position(world, unit))?;
    }
    if matches!(unit.entity_class, 4 | 17 | 19 | 32) {
        output.write_f(unit.mech_base_rotation.unwrap_or(unit.rotation))?; // mech base rotation
    }
    write_unit_controller_sync(output, world, unit)?;
    output.write_f(if unit.entity_class == 3 {
        1.0
    } else {
        unit.elevation.clamp(0.0, 1.0)
    })?;
    output.write_d(unit.flag)?; // flag
    output.write_f(unit.health)?;
    let attacking = world
        .map(|world| {
            let controller = controlling_session_for_unit(world, unit.id);
            super::visibility::firing(world, unit, controller.as_ref())
        })
        .unwrap_or_else(|| {
            unit.attack_damage > 0.0
                && (unit.x - aim_x).hypot(unit.y - aim_y) > 0.001
                && (unit.x - aim_x).hypot(unit.y - aim_y) <= unit.attack_range
        });
    output.write_bool(attacking)?;
    if unit.entity_class == 39 {
        output.write_f(timed_kill_lifetime)?; // TimedKillUnit.lifetime
    }
    output.write_i(mining_position.unwrap_or(-1))?;
    write_unit_mounts(
        output,
        world,
        unit.id,
        unit.unit_type,
        (aim_x, aim_y),
        attacking,
    )?;
    if matches!(unit.entity_class, 5 | 23 | 26 | 36) {
        output.write_i(i32::try_from(unit.payloads.len()).unwrap_or(i32::MAX))?;
        for carried in &unit.payloads {
            write_carried_payload(output, carried)?;
        }
    }
    let overlay: Option<crate::network::world::UnitBuildPlan> =
        build_plan.map(|plan| crate::network::world::UnitBuildPlan {
            breaking: plan.breaking,
            position: plan.position,
            block: plan.block,
            rotation: plan.rotation,
            config: plan.config.clone(),
        });
    let plans: Vec<crate::network::world::UnitBuildPlan> = if !unit.build_plans.is_empty() {
        unit.build_plans.clone()
    } else {
        overlay.into_iter().collect()
    };
    write_unit_plans_queue(output, &plans, true)?;
    output.write_f(unit.rotation)?;
    output.write_f(unit.shield)?;
    output.write_bool(false)?; // spawned by core
    let (carried_item, carried_amount) = crate::network::units::unit_fields::stack_record(unit);
    output.write_s(carried_item)?;
    output.write_i(carried_amount)?;
    crate::network::units::unit_fields::write_statuses(
        output,
        &unit.statuses,
        unit.status_effect,
        unit.status_duration,
    )?;
    output.write_b(unit.team)?;
    if unit.entity_class == 39 {
        output.write_f(crate::network::units::controller::missile_age(
            unit,
            timed_kill_lifetime,
        ))?;
    }
    output.write_s(unit.unit_type)?;
    // BuilderComp syncs the update toggle even when the queue is empty.
    output.write_bool(unit.update_building)?;
    output.write_f(unit.velocity_x)?;
    output.write_f(unit.velocity_y)?;
    output.write_f(unit.x)?;
    output.write_f(unit.y)?;
    Ok(())
}
