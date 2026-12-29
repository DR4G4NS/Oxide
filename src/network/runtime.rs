//! Runtime/lifecycle commands.
//!
//! Extracted from `listener.rs` (P2 listener split): the long-running
//! `spawn_runtime_commands` task that executes console/runtime commands
//! (save/load/map cycle/team ops/kick) against the world store.

mod restore;
mod rounds;
mod rules;

use crate::network::combat::enemy::cancel_transient_world_actions;
use crate::network::combat::enemy::hostile_unit_count;
use crate::network::listener::mode_transition_rules;
use crate::network::listener::*;
use crate::network::protocol::*;
use crate::network::units::parse_unit_type;
use crate::network::units::spawn_enemy_units;
use crate::network::world::{core_world_for_team, RuntimeCommand, SessionPlayer};
use crate::network::world::{PendingConnection, WorldStore};
use crate::state::game_state::GameMode;
use dashmap::DashMap;
use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tracing::{error, info, warn};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ModeActionReconciliation {
    pub(crate) builds: usize,
    pub(crate) breaks: usize,
    pub(crate) plans: usize,
    pub(crate) active_plans: usize,
}

/// Cancels authoritative construction work together with its TeamPlans and
/// per-session deduplication mirrors. Callers hold `persistence_lock`; no
/// cost/refund path is run during a rules switch.
pub(crate) fn reconcile_mode_transition_actions(
    world: &crate::network::world::DynamicWorld,
) -> ModeActionReconciliation {
    let result = ModeActionReconciliation {
        builds: world.pending_builds.len(),
        breaks: world.pending_breaks.len(),
        plans: world
            .team_build_plans
            .read()
            .teams
            .iter()
            .map(|team| team.plans.len())
            .sum(),
        active_plans: world
            .player_sessions
            .iter()
            .map(|session| session.active_plans.len())
            .sum(),
    };
    world.pending_builds.clear();
    world.pending_breaks.clear();
    world.team_build_plans.write().teams.clear();
    for mut session in world.player_sessions.iter_mut() {
        session.active_plans.clear();
    }
    result
}

/// Commits the world-state half of a runtime `SetMode` switch. The caller
/// holds `persistence_lock`. Pending ConstructBlocks are left in place so
/// `ConstructBlock.construct` can re-read the new `infiniteResources` flag.
/// Returns how many stale wave-team units were removed.
pub(crate) fn apply_mode_switch_world_state(
    world: &crate::network::world::DynamicWorld,
    game_mode: GameMode,
    next_rules: crate::network::units::WaveRules,
    next_enemy_spawns: Vec<(i16, i16)>,
) -> usize {
    let previous_wave_team = world.wave_rules.read().wave_team;
    let previous = crate::network::buildings::area::Area::from(&*world.wave_rules.read());
    let next = crate::network::buildings::area::Area::from(&next_rules);
    *world.game_state.mode.write() = game_mode;
    *world.wave_rules.write() = next_rules;
    crate::network::buildings::area::changed(world, previous, next);
    crate::network::simulation::objectives::restore_flags(world, &[]);
    world.wave_rules.read().publish_settings(&world.game_state);
    // Official Logic.play(): the first wave countdown uses the newly
    // selected rules' initial spacing.
    *world.game_state.wave_time.write() = world.wave_rules.read().initial_wave_spacing;
    // A rules update keeps live marker order. The mode controls whether
    // a wave also uses the current core list.
    *world.enemy_spawns.write() = next_enemy_spawns;
    let mut removed_wave_units = 0usize;
    if matches!(
        game_mode,
        GameMode::Pvp | GameMode::Sandbox | GameMode::Editor
    ) {
        // PvP/Sandbox never run the enemy simulation
        // (`simulate_waves_and_enemies` early-outs), so wave units carried
        // over from the previous mode would freeze in place as invulnerable
        // ghosts. Remove the finished game's wave-team units; other teams'
        // factory/console-spawned units stay.
        let stale_ids: Vec<i32> = world
            .enemies
            .iter()
            .filter(|enemy| enemy.team == previous_wave_team)
            .map(|enemy| enemy.id)
            .collect();
        for unit_id in stale_ids {
            world.enemies.remove(&unit_id);
            world.unregister_unit_group(unit_id);
            removed_wave_units += 1;
        }
        if removed_wave_units > 0 {
            // In-flight damage from the finished game must not land after
            // the switch.
            world.projectiles.clear();
            world.pending_projectiles.clear();
            world.weapon_aims.clear();
            world
                .game_state
                .enemies_count
                .store(hostile_unit_count(world), Ordering::Relaxed);
        }
    }
    // Clear the queued routes and unit-specific controller state with the plans.
    world.strategy.bases.lock().clear();
    world.game_state.extras.builders.clear();
    // Cleared units and the new spawn set change navigation consumers.
    world.navigation_revision.fetch_add(1, Ordering::Relaxed);
    // A runtime mode switch starts a fresh game on the same world. Carrying
    // a stale game-over flag into the new mode would make the rotation loop
    // re-host (destroying the switched world) after roundExtraTime ticks —
    // previously only Sandbox cleared it, so Survival/PvP/Attack switches
    // corrupted the running world whenever a previous game had ended.
    *world.strategy.winner.lock() = None;
    world.game_state.game_over.store(false, Ordering::Relaxed);
    *world.game_state.game_stats.write() = Default::default();
    removed_wave_units
}

fn valid_slot(slot: &str) -> bool {
    !slot.is_empty()
        && slot.len() <= 64
        && slot
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

fn slot_parts(base: &Path) -> (&str, &str) {
    let stem = base
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("world-delta");
    let extension = base
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("json");
    (stem, extension)
}

pub fn save_slot_path(base: &Path, slot: &str) -> std::io::Result<PathBuf> {
    if !valid_slot(slot) {
        return Err(Error::new(ErrorKind::InvalidInput, "invalid save slot"));
    }
    let (stem, extension) = slot_parts(base);
    Ok(base.with_file_name(format!("{stem}-{slot}.{extension}")))
}

fn list_save_slots(base: &Path) -> std::io::Result<Vec<String>> {
    let (stem, extension) = slot_parts(base);
    let prefix = format!("{stem}-");
    let directory = base
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut files = Vec::new();
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Some(suffix) = name.strip_prefix(&prefix) else {
            continue;
        };
        let Some((slot, ext)) = suffix.rsplit_once('.') else {
            continue;
        };
        if ext != extension && ext != "msav" {
            continue;
        }
        if valid_slot(slot) && entry.file_type()?.is_file() {
            files.push(name);
        }
    }
    files.extend(crate::network::wire::persistence::autosave::list(base)?);
    files.sort();
    Ok(files)
}

pub fn spawn_runtime_commands(
    store: WorldStore,
    connections: Arc<DashMap<i32, PendingConnection>>,
    receiver: tokio::sync::mpsc::UnboundedReceiver<RuntimeCommand>,
    admin: crate::state::administration::Administration,
) {
    spawn_host_commands(store, connections, receiver, admin, None)
}

pub(crate) fn spawn_host_commands(
    store: WorldStore,
    connections: Arc<DashMap<i32, PendingConnection>>,
    mut receiver: tokio::sync::mpsc::UnboundedReceiver<RuntimeCommand>,
    admin: crate::state::administration::Administration,
    mut service: Option<crate::network::listener::hosting::Service>,
) {
    tokio::spawn(async move {
        let finished = store
            .load()
            .game_state
            .round_finished
            .clone()
            .unwrap_or_default();
        let mut rotation = None;
        // Votes expire in real time, including while simulation is paused.
        let mut timer = tokio::time::interval(std::time::Duration::from_millis(100));
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let command = tokio::select! {
                biased;
                () = finished.notified() => {
                    if let rounds::Action::Close = rounds::settle_hosted_round(&store, &connections, &admin, &mut rotation) {
                        if let Some(service) = &mut service {
                            service.stop().await;
                        }
                        info!("Game over, no next map. Stopped server.");
                    }
                    continue;
                }
                () = rounds::wait_for_rotation(&rotation) => {
                    if let rounds::Action::Close = rounds::load_scheduled_round(&store, &connections, &admin, &mut rotation) {
                        if let Some(service) = &mut service {
                            service.stop().await;
                        }
                    }
                    continue;
                }
                _ = timer.tick() => {
                    let now = std::time::Instant::now();
                    if admin.vote_due(now) {
                        crate::network::listener::expire_vote(&store.load(), &connections, &admin, now);
                    }
                    continue;
                }
                next = receiver.recv() => match next {
                    Some(c) => c,
                    None => break,
                },
            };
            // Admission and map publication share a lock. Wait for the
            // socket owners outside it so pending teardowns can finish.
            if let RuntimeCommand::Stop(reply) = command {
                rotation = None;
                let count = {
                    let _boundary = store.transition.lock();
                    crate::network::session::stop_hosting(&store.load(), &connections, &admin)
                };
                if let Some(service) = &mut service {
                    service.stop().await;
                }
                let _ = reply.send(count);
                continue;
            }
            let pending = if let Some(host) = &service {
                match host.reserve_game_port(&command).await {
                    Ok(value) => value,
                    Err(err) => {
                        warn!("Cannot reopen game sockets: {err}");
                        continue;
                    }
                }
            } else {
                None
            };
            let _boundary = store.transition.lock();
            let world = store.load();
            match command {
                RuntimeCommand::Campaign(request) => {
                    use crate::state::CampaignCommand;
                    let result = match request {
                        CampaignCommand::Play { sector, map } => {
                            crate::network::wire::bootstrap::campaign::play(
                                &store,
                                &connections,
                                &sector,
                                map.as_deref(),
                            )
                            .map(|status| {
                                format!(
                                    "campaign playing {} clients={}",
                                    status.map_name, status.restreamed
                                )
                            })
                        }
                        CampaignCommand::Launch { sector, selection } => {
                            crate::network::wire::bootstrap::campaign::launch_sector(
                                &store,
                                &connections,
                                &sector,
                                selection,
                            )
                            .map(|status| {
                                format!(
                                    "campaign launched {} clients={}",
                                    status.map_name, status.restreamed
                                )
                            })
                        }
                        other => crate::network::simulation::campaign::command(
                            &world,
                            &connections,
                            other,
                        ),
                    };
                    match result {
                        Ok(text) => info!("{}", text),
                        Err(e) => warn!("Campaign command failed: {}", e),
                    }
                }
                RuntimeCommand::Stop(_) => unreachable!("handled before locking the world"),
                RuntimeCommand::Shutdown(reply) => {
                    *store.shutdown.lock() = Some(reply);
                    break;
                }
                RuntimeCommand::ListSaves(reply) => {
                    let _ = reply.send(list_save_slots(world.save_path()));
                }
                RuntimeCommand::Save(slot) => match save_slot_path(&world.save_path, &slot)
                    .and_then(|path| {
                        let _guard = world.persistence_lock.lock();
                        persist_tiles(
                            &path,
                            &world.tiles,
                            &world.game_state,
                            &world.enemies,
                            &world.base_buildings,
                            &world.player_profiles,
                            &world.building_commands,
                            &world.unit_orders,
                            &world.team_build_plans.read(),
                            world.as_ref(),
                            &world.logic_flags,
                            &world.puddles,
                            checkpoint_rules_json(&world),
                        )
                        .map(|_| path)
                    }) {
                    Ok(path) => info!("Saved runtime world to {}", path.display()),
                    Err(err) => warn!("Could not save slot '{}': {}", slot, err),
                },
                RuntimeCommand::SaveMsav(slot) => {
                    let path =
                        save_slot_path(&world.save_path, &slot).map(|p| p.with_extension("msav"));
                    let result = path.and_then(|path| {
                        let _guard = world.persistence_lock.lock();
                        let bytes = crate::engine::msav_roundtrip::export_msav_world(&world)?;
                        std::fs::write(&path, bytes)?;
                        Ok(path)
                    });
                    match result {
                        Ok(path) => info!("Exported .msav world to {}", path.display()),
                        Err(err) => warn!("Could not export .msav slot '{}': {}", slot, err),
                    }
                }
                RuntimeCommand::LoadMsav(slot) => {
                    restore::restore_slot(
                        restore::Slot::Native(slot),
                        &store,
                        &connections,
                        &admin,
                    );
                }
                RuntimeCommand::Load(slot) => {
                    restore::restore_slot(restore::Slot::Json(slot), &store, &connections, &admin);
                }
                RuntimeCommand::LoadAutosave => match restore::automatic(&world) {
                    Ok(slot) => restore::restore_slot(slot, &store, &connections, &admin),
                    Err(err) => warn!("Could not select an autosave: {err}"),
                },
                RuntimeCommand::Kick { target, reason } => {
                    use crate::network::packets::KickReason;
                    let wanted = target.to_lowercase();
                    let mut matched = 0;
                    let sessions: Vec<_> = world
                        .player_sessions
                        .iter()
                        .map(|player| (player.id, player.uuid.clone(), player.name.clone()))
                        .collect();
                    for (id, uuid, name) in sessions {
                        let Some(connection) = connections
                            .get(&connection_for_player(id))
                            .map(|entry| entry.value().clone())
                        else {
                            continue;
                        };
                        let ip = connection.ip.to_string();
                        let matches = if reason == KickReason::Banned {
                            // An address ban also applies to previous users of
                            // that address, even if their current IP differs.
                            admin.banned_uuids.contains(&uuid) || admin.banned_ips.contains(&ip)
                        } else {
                            name.to_lowercase() == wanted || ip == target || uuid == target
                        };
                        if !matches {
                            continue;
                        }
                        if !connection.disconnect(reason.clone()) {
                            continue;
                        }
                        matched += 1;
                        admin.handle_kicked(&uuid, &ip, reason.cooldown());
                        let notice = match reason {
                            KickReason::Kick => {
                                format!("[scarlet]{name}[scarlet] has been kicked by the server.")
                            }
                            KickReason::Banned => format!("[scarlet]{name} has been banned."),
                            _ => continue,
                        };
                        if let Ok(frame) = encode_typeio_string(&notice).and_then(|payload| {
                            frame_generated_packet(SEND_MESSAGE_PACKET_ID, &payload, false)
                        }) {
                            broadcast(&connections, frame);
                        }
                    }
                    if matched == 0 {
                        warn!("No matching player for kick '{}'", target);
                    }
                }
                RuntimeCommand::Say(message) => {
                    if let Ok(payload) =
                        encode_typeio_string(&format!("[accent][Server][] {message}"))
                    {
                        if let Ok(frame) =
                            frame_generated_packet(SEND_MESSAGE_PACKET_ID, &payload, false)
                        {
                            broadcast(&connections, frame);
                        }
                    }
                }
                RuntimeCommand::RunWave => {
                    if !world.game_state.is_hosting.load(Ordering::Relaxed) {
                        warn!("Not hosting. Host a game first.");
                        continue;
                    }
                    let _guard = world.persistence_lock.lock();
                    crate::network::combat::enemy::spawn_wave(&world, &connections);
                    info!("Wave spawned.");
                }
                RuntimeCommand::FillItems(name) => {
                    if !world.game_state.is_hosting.load(Ordering::Relaxed) {
                        warn!("Not playing. Host first.");
                        continue;
                    }
                    let Some(team) = crate::network::wire::bootstrap::team_by_name(
                        name.as_deref().unwrap_or("sharded"),
                    ) else {
                        warn!("No team with that name found.");
                        continue;
                    };
                    let _guard = world.persistence_lock.lock();
                    if crate::network::core_inventory::fill_core_items(&world, team) {
                        crate::network::simulation::campaign::discoveries(&world, &connections);
                        info!("Core filled.");
                    } else {
                        warn!("That team has no cores.");
                    }
                }
                RuntimeCommand::GameOver => {
                    // Winner is the waveTeam (enemy team 2) like the official
                    // `gameover` command: ServerControl fires
                    // GameOverEvent(state.rules.waveTeam) -> Call.updateGameOver.
                    if !world.game_state.is_hosting.load(Ordering::Acquire) {
                        warn!("Not playing a map.");
                        continue;
                    }
                    if let Some(signal) = world.game_state.round_finished.as_ref().filter(|_| {
                        world.game_state.game_over.load(Ordering::Acquire) && rotation.is_some()
                    }) {
                        // A forced end during the grace period replaces that
                        // timer. It does not charge a campaign loss twice.
                        let enemy = world.wave_rules.read().wave_team;
                        *world.strategy.winner.lock() = Some(enemy);
                        signal.notify_one();
                    } else {
                        emit_game_over_packet(&world, &connections);
                    }
                    info!("Force Game Over triggered.");
                }
                RuntimeCommand::Waves(wave) => {
                    if let Some(wave) = wave {
                        world.game_state.wave.store(wave, Ordering::Relaxed);
                        *world.game_state.wave_time.write() = 3600.;
                        info!("Wave counter set to {wave}.");
                    } else {
                        *world.game_state.wave_time.write() = 0.;
                        info!("Next wave will dispatch on the next simulation tick.");
                    }
                    world.persistence_dirty.store(true, Ordering::Release);
                }
                RuntimeCommand::WaveTimer { value, seconds } => {
                    let ticks = if seconds { value * 60. } else { value };
                    if !ticks.is_finite() {
                        warn!("Wave countdown must be finite.");
                        continue;
                    }
                    *world.game_state.wave_time.write() = ticks;
                    world.persistence_dirty.store(true, Ordering::Release);
                    info!(
                        "Wave countdown set to {ticks:.0} ticks ({value} {}).",
                        if seconds { "seconds" } else { "ticks" }
                    );
                }
                RuntimeCommand::SpawnEnemy { unit, count, x, y } => {
                    let Some(unit_type) = parse_unit_type(&unit) else {
                        warn!(
                            "Cannot spawn '{}': unknown unit name or unsupported id",
                            unit
                        );
                        continue;
                    };
                    let spawned = spawn_enemy_units(&world, &connections, unit_type, count, x, y);
                    if spawned == 0 {
                        // B13: strict mode rejects unit spawns without an
                        // enemy_spec instead of silently dropping them (same
                        // policy as map spawn groups and logic `spawn`).
                        if world.game_state.strict_mode.load(Ordering::Relaxed)
                            && crate::network::units::enemy_spec(unit_type).is_none()
                        {
                            error!(
                                "strict mode: console spawn of unsupported unit '{}' rejected",
                                unit
                            );
                        } else {
                            warn!(
                                "Could not spawn '{}' x{}: unsupported unit, zero count, or no enemy spawns",
                                unit, count
                            );
                        }
                    } else {
                        info!("Spawned {} enemy {} unit(s) at team 2", spawned, unit);
                    }
                }
                RuntimeCommand::HostMap { map, mode } => {
                    match host_map(&store, &connections, &map, &mode, Some(&admin)) {
                        Ok(result) => info!(
                            "Console `host {} {}` -> map '{}', {} re-streamed, {} kicked",
                            map, mode, result.map_name, result.restreamed, result.kicked
                        ),
                        Err(err) => warn!("Could not host map '{}': {}", map, err),
                    }
                }
                RuntimeCommand::SetTeam { player, team } => {
                    let Some(team_id) = parse_team_id(&team) else {
                        warn!("Cannot assign team '{}': unknown team name or id", team);
                        continue;
                    };
                    let target = player.to_lowercase();
                    let sessions: Vec<SessionPlayer> = world
                        .player_sessions
                        .iter()
                        .map(|entry| entry.value().clone())
                        .collect();
                    let Some(session) = sessions.iter().find(|session| {
                        session.name.to_lowercase() == target
                            || session.uuid.eq_ignore_ascii_case(&target)
                    }) else {
                        warn!("No connected player matched '{}'", player);
                        continue;
                    };
                    if !crate::network::wire::auth::assign_player_team(&world, session, team_id) {
                        warn!("Player '{}' has no live combat state", session.name);
                        continue;
                    }
                    let _ = crate::network::wire::transfer::broadcast_player_snapshot(
                        session,
                        &world,
                        &connections,
                    );
                    info!("Assigned player '{}' to team {}", session.name, team_id);
                }
                RuntimeCommand::NextMap => {
                    let current_mode = *world.game_state.mode.read();
                    let previous = world.game_state.map_name.read().clone();
                    let mode = format!("{current_mode:?}").to_lowercase();
                    match admin.next_round(
                        current_mode,
                        &previous,
                        world.game_state.campaign_archive.as_ref(),
                    ) {
                        Some(next) => {
                            info!("Console `nextmap` -> hosting '{}'", next);
                            if let Err(err) =
                                host_map(&store, &connections, &next, &mode, Some(&admin))
                            {
                                warn!("Could not host next map '{}': {}", next, err);
                            }
                        }
                        None => warn!("No map rotation configured; nextmap does nothing"),
                    }
                }
                RuntimeCommand::Pause(paused) => {
                    world.strategy.activity.lock().empty_pause = false;
                    // Manual pause/resume: clear the auto-pause marker so the
                    // PvP auto-pause logic never overrides an explicit
                    // console command (official `pause`/`resume`).
                    world
                        .game_state
                        .pvp_auto_paused
                        .store(false, Ordering::Relaxed);
                    world.game_state.is_paused.store(paused, Ordering::Relaxed);
                    info!(
                        "Console {} the game",
                        if paused { "paused" } else { "resumed" }
                    );
                }
                RuntimeCommand::SetRule { key, value } => {
                    rules::change(&world, &admin, connections.as_ref(), &key, value, false);
                }
                RuntimeCommand::PatchTeams(value) => {
                    rules::change(
                        &world,
                        &admin,
                        connections.as_ref(),
                        "teams",
                        Some(value),
                        true,
                    );
                }
                RuntimeCommand::SetMode { mode } => {
                    if crate::network::simulation::campaign::managed(&world) {
                        warn!("Use host to leave the active campaign before changing mode");
                        continue;
                    }
                    let game_mode = GameMode::from_name(&mode);
                    let Some(game_mode) = game_mode else {
                        warn!("Unknown game mode '{}'; leaving mode unchanged", mode);
                        continue;
                    };
                    // P0-6: transactional mode switch. The preset is applied
                    // to the LIVE WaveRules (re-derived from the map template
                    // so survival restores the map's original values after a
                    // sandbox session), teams are recomputed, every client is
                    // re-streamed with the same personalized Rules, and any
                    // error aborts BEFORE the first mutation.
                    let mut next_rules = match mode_transition_rules(&world, game_mode) {
                        Ok(rules) => rules,
                        Err(err) => {
                            warn!(
                                "SetMode: cannot re-derive map rules from template ({}); leaving mode unchanged",
                                err
                            );
                            continue;
                        }
                    };
                    crate::network::wire::bootstrap::apply_global_rules(&mut next_rules, &admin);
                    let next_enemy_spawns =
                        crate::network::wire::bootstrap::generation::ordered_markers(
                            &world,
                            &world.enemy_spawns.read(),
                        );
                    // Vanilla `Call.setRules` (id 119). WorldDataBegin plus a
                    // full world restream is the host-map path. ConstructBlock
                    // re-reads `infiniteResources` every update, so pending
                    // work is kept: a survival plan finishes on the next tick
                    // once sandbox is live, and a sandbox→survival switch
                    // keeps the ConstructBuild the client is already drawing.
                    let rules_json =
                        match crate::network::wire::bootstrap::client_visible_rules_json(
                            &world,
                            &next_rules,
                        ) {
                            Ok(json) => json,
                            Err(err) => {
                                warn!(
                                "SetMode: cannot project rules JSON ({}); leaving mode unchanged",
                                err
                            );
                                continue;
                            }
                        };
                    let rules_frame =
                        match crate::network::wire::encode_set_rules_frame(&rules_json) {
                            Ok(frame) => frame,
                            Err(err) => {
                                warn!(
                                    "SetMode: cannot encode SetRules ({}); leaving mode unchanged",
                                    err
                                );
                                continue;
                            }
                        };

                    // Freeze the construction writer only for the rules
                    // commit. Do not cancel ConstructBlocks: vanilla
                    // ConstructBlock.construct/deconstruct re-reads the live
                    // rules, and cancelling left the client's ghost with no
                    // BeginPlace (tile.build is already ConstructBuild).
                    let transition_guard = world.persistence_lock.lock();
                    use crate::network::simulation::teams::assignment;
                    let sessions = assignment::ordered_sessions(&world);
                    let teams = assignment::reload(&world, &world, &next_rules, &sessions);
                    let pvp = next_rules.pvp;

                    // Commit: mode, live rules, spawn set, authority flags,
                    // teams (see apply_mode_switch_world_state for the full
                    // world-state reset).
                    let removed_wave_units = apply_mode_switch_world_state(
                        &world,
                        game_mode,
                        next_rules,
                        next_enemy_spawns,
                    );
                    let mut player_snapshots = Vec::new();
                    for (mut session, team) in sessions.into_iter().zip(teams) {
                        let (spawn_x, spawn_y) = core_world_for_team(&world, team);
                        let Some(mut combat) = world.players.get_mut(&session.unit_id) else {
                            continue;
                        };
                        let team_changed = combat.team != team;
                        combat.team = team;
                        // Vanilla setRules does not teleport. Only a real team
                        // reassignment (entering/leaving PvP) moves the unit.
                        if team_changed {
                            combat.x = spawn_x;
                            combat.y = spawn_y;
                        }
                        let profile = combat.clone();
                        drop(combat);
                        world
                            .player_profiles
                            .insert(session.uuid.clone(), profile.clone());
                        if team_changed {
                            session.x = spawn_x;
                            session.y = spawn_y;
                            world
                                .player_sessions
                                .insert(session.unit_id, session.clone());
                            player_snapshots.push(session);
                        }
                    }
                    if pvp {
                        // Entering PvP: release any manual pause; the
                        // auto-pause (waiting for both teams) takes over.
                        world.game_state.is_paused.store(false, Ordering::Relaxed);
                        world
                            .game_state
                            .pvp_auto_paused
                            .store(true, Ordering::Relaxed);
                    } else {
                        world.game_state.is_paused.store(false, Ordering::Relaxed);
                        world
                            .game_state
                            .pvp_auto_paused
                            .store(false, Ordering::Relaxed);
                    }
                    world.persistence_dirty.store(true, Ordering::Relaxed);
                    drop(transition_guard);

                    for connection in connections.iter() {
                        enqueue_outbound(&connection, rules_frame.clone(), true);
                    }
                    for session in player_snapshots {
                        let _ = crate::network::wire::transfer::broadcast_player_snapshot(
                            &session,
                            &world,
                            &connections,
                        );
                    }
                    if removed_wave_units > 0 {
                        info!(
                            "Mode switch removed {} stale wave-team unit(s) for {:?}",
                            removed_wave_units, game_mode
                        );
                    }
                    info!("Game mode switched to {:?}", game_mode);
                }
            }
            if let (Some(sockets), Some(host)) = (pending, &mut service) {
                if store.load().game_state.is_hosting.load(Ordering::Acquire) {
                    host.listen(sockets, &store, &connections, &admin);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::world::{
        DynamicWorld, EnemyUnit, PlayerCombatState, SessionPlayer, UnitAuthority,
    };
    use dashmap::DashMap;
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64};
    use std::sync::Arc;

    fn mode_enemy_spawns(
        base: Vec<(i16, i16)>,
        buildings: &[crate::engine::world_stream::NetworkBuilding],
        mode: GameMode,
        team: u8,
    ) -> Vec<(i16, i16)> {
        let mut world = test_world();
        for (x, y) in base {
            world.overlays[y as usize * 40 + x as usize] = 1;
        }
        for b in buildings {
            crate::network::world::register_team_core(
                &world,
                b.team,
                crate::network::world::TeamCore {
                    position: b.position,
                    block: b.block,
                    health: b.health,
                    max_health: b.health,
                },
            );
        }
        let mut rules = world.wave_rules.read().clone();
        rules.attack_mode = mode == GameMode::Attack;
        rules.wave_team = team;
        *world.enemy_spawns.write() = crate::network::wire::bootstrap::generation::markers(&world);
        crate::network::units::console_spawns(&world, &rules)
    }

    #[test]
    fn mode_switch_keeps_selected_spawns_when_the_template_had_more() {
        let mut world = test_world();
        world.overlays[45] = 1;
        world.overlays[42] = 1;
        world
            .game_state
            .extras
            .overlay_overrides
            .insert((2 << 16) | 1, 0);
        world
            .game_state
            .extras
            .overlay_overrides
            .insert((9 << 16) | 3, 1);
        crate::network::world::register_team_core(
            &world,
            2,
            crate::network::world::TeamCore {
                position: (2 << 16) | 1,
                block: 339,
                health: 4000.,
                max_health: 4000.,
            },
        );
        let mut rules = world.wave_rules.read().clone();
        rules.attack_mode = true;
        rules.waves_spawn_at_cores = false;
        let spawns = crate::network::units::console_spawns;
        *world.enemy_spawns.write() = crate::network::wire::bootstrap::generation::markers(&world);
        assert_eq!(spawns(&world, &rules), [(5, 1), (9, 3)]);
        rules.waves_spawn_at_cores = true;
        assert_eq!(spawns(&world, &rules), [(5, 1), (9, 3), (2, 1)]);
        let refresh = crate::network::wire::bootstrap::generation::ordered_markers;
        assert_eq!(refresh(&world, &[(9, 3), (5, 1)]), [(9, 3), (5, 1)]);
        assert_eq!(refresh(&world, &[(9, 3), (9, 3)]), [(5, 1), (9, 3)]);
        assert_eq!(refresh(&world, &[(9, 3), (2, 1)]), [(5, 1), (9, 3)]);
    }

    fn test_world() -> DynamicWorld {
        let state = crate::state::game_state::GameState::new();
        state.start_hosting(
            "mode-switch-test".into(),
            crate::state::game_state::GameMode::Survival,
        );
        DynamicWorld {
            game_state: state,
            width: 40,
            height: 40,
            sharded_unit_cap: 8,
            core_position: (20 << 16) | 20,
            core_max_health: 6_000.0,
            cores: DashMap::new(),
            team_core_lists: DashMap::new(),
            base_blocks: vec![0; 40 * 40],
            base_centers: vec![false; 40 * 40],
            tile_data: Vec::new(),
            tile_extras: Vec::new(),
            base_building_templates: Vec::new(),
            base_buildings: DashMap::new(),
            floors: vec![0; 40 * 40],
            overlays: vec![0; 40 * 40],
            enemy_spawns: parking_lot::RwLock::new(Vec::new()),
            enemies: DashMap::new(),
            players: DashMap::new(),
            player_sessions: DashMap::new(),
            player_profiles: DashMap::new(),
            building_commands: DashMap::new(),
            unit_orders: DashMap::new(),
            next_player_unit_id: AtomicI32::new(2_500_000),
            next_enemy_id: AtomicI32::new(3_000_100).into(),
            unit_group_order: Default::default(),
            strategy: Default::default(),
            projectiles: DashMap::new(),
            pending_projectiles: Default::default(),
            weapon_aims: Default::default(),
            next_projectile_id: AtomicI32::new(4_000_000),
            heal_suppression: DashMap::new(),
            tiles: DashMap::new(),
            pending_builds: DashMap::new(),
            pending_breaks: DashMap::new(),
            mineable_ore: std::sync::OnceLock::new(),
            mono_mining_targets: DashMap::new(),
            tile_footprint: DashMap::new(),
            navigation_revision: AtomicU64::new(0),
            toward_navigation: Default::default(),
            ground_navigation: parking_lot::Mutex::new(None),
            leg_navigation: parking_lot::Mutex::new(None),
            naval_navigation: parking_lot::Mutex::new(None),
            hover_navigation: parking_lot::Mutex::new(None),
            save_path: std::env::temp_dir().join("mode-switch-test.json"),
            network_template: Arc::new(Vec::new()),
            persistence_dirty: AtomicBool::new(false),
            persistence_lock: parking_lot::Mutex::new(()),
            logic_flags: DashMap::new(),
            logic_executors: DashMap::new(),
            logic_display_commands: DashMap::new(),
            team_build_plans: parking_lot::RwLock::new(crate::engine::typeio::TeamBlocks::default()),
            wave_rules: parking_lot::RwLock::new(crate::network::units::WaveRules::default()),
            puddles: crate::network::buildings::puddles::PuddleSystem::new(),
            building_last_damage: DashMap::new(),
        }
    }

    #[test]
    fn rejected_serialization_leaves_the_previous_live_and_saved_rule() {
        use crate::network::outbound::capture::CapturedPackets;
        use crate::state::administration::Administration;
        use rand::{distributions::Alphanumeric, Rng, SeedableRng};
        use serde_json::json;

        let path =
            std::env::temp_dir().join(format!("oxide-frame-{:016x}.json", rand::random::<u64>()));
        let admin = Administration::with_file(path.clone());
        let out = CapturedPackets::default();
        let mut world = test_world();
        world.network_template = Arc::new(include_bytes!("../dummy_world.dat").to_vec());
        let set = |s: &str| rules::change(&world, &admin, &out, "mission", Some(json!(s)), false);
        set("orbit");
        let before = world.wave_rules.read().clone();
        let saved = std::fs::read(&path).unwrap();
        let dense: String = rand::rngs::StdRng::seed_from_u64(1609)
            .sample_iter(Alphanumeric)
            .take(26_000)
            .map(char::from)
            .collect();
        for mission in [dense, "🪐".repeat(8192)] {
            world.persistence_dirty.store(false, Ordering::Relaxed);
            set(&mission);
            assert_eq!(out.0.lock().len(), 1);
            assert_eq!(*world.wave_rules.read(), before);
            assert!(!world.persistence_dirty.load(Ordering::Relaxed));
            assert_eq!(admin.stored_rules().values["mission"], "orbit");
            assert_eq!(std::fs::read(&path).unwrap(), saved);
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn rule_storage_failure_keeps_the_last_override_and_sends_no_frame() {
        use crate::network::outbound::capture::CapturedPackets;
        use crate::state::administration::Administration;
        use serde_json::json;
        use std::fs;

        let dir = std::env::temp_dir().join(format!("oxide-global-{:016x}", rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("admin.json");
        let saved = dir.join("previous.json");
        let admin = Administration::with_file(path.clone());
        let out = CapturedPackets::default();
        let mut world = test_world();
        world.network_template = Arc::new(include_bytes!("../dummy_world.dat").to_vec());
        let assign = |value| rules::change(&world, &admin, &out, "teams", value, false);
        let first = json!({"1":{"cheat":true}});
        assign(Some(first.clone()));
        assert_eq!(out.0.lock().len(), 1);
        let before = world.wave_rules.read().clone();
        assert!(before.team_rule(1).cheat);
        let revision = world.navigation_revision.load(Ordering::Relaxed);
        world.persistence_dirty.store(false, Ordering::Relaxed);

        // Force the final rename to fail, even when the test runs as root.
        fs::rename(&path, &saved).unwrap();
        fs::create_dir(&path).unwrap();
        for value in [Some(json!({"7":{"rtsAi":true}})), None] {
            assign(value);
            assert_eq!(out.0.lock().len(), 1);
            assert_eq!(*world.wave_rules.read(), before);
            assert_eq!(world.navigation_revision.load(Ordering::Relaxed), revision);
            assert!(!world.persistence_dirty.load(Ordering::Relaxed));
            assert_eq!(admin.stored_rules().values["teams"], first);
            assert!(admin.stored_rules().replace_teams);
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        }

        fs::remove_dir(&path).unwrap();
        fs::rename(&saved, &path).unwrap();
        assign(None);
        assert_eq!(out.0.lock().len(), 2);
        assert_eq!(*world.wave_rules.read(), before);
        assert!(Administration::with_file(path.clone())
            .rules_overrides_snapshot()
            .is_empty());
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[tokio::test]
    async fn runwave_and_fillitems_use_live_teams_even_when_wave_clock_is_paused() {
        use crate::network::world::{register_team_core, TeamCore};
        let world = test_world();
        *world.wave_rules.write() = sandbox_rules();
        world.wave_rules.write().wave_spacing = 3712.;
        world.game_state.is_paused.store(true, Ordering::Relaxed);
        for (team, block, position) in [(2, 340, 3), (2, 339, 10), (227, 342, 15)] {
            register_team_core(
                &world,
                team,
                TeamCore {
                    position,
                    block,
                    health: 3000.,
                    max_health: 3000.,
                },
            );
        }
        let store = WorldStore::new(world);
        let world = store.load();
        let state = &world.game_state;
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        spawn_runtime_commands(
            store,
            Arc::new(DashMap::new()),
            rx,
            crate::state::administration::Administration::new(),
        );
        let sync = || async {
            // The pause command runs on the same FIFO as the operator commands.
            let value = !state.is_paused.load(Ordering::Relaxed);
            tx.send(RuntimeCommand::Pause(value)).unwrap();
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                while state.is_paused.load(Ordering::Relaxed) != value {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
        };
        let before = state.core_items.read().clone();
        let fill = |team: &str| {
            tx.send(RuntimeCommand::FillItems(Some(team.into())))
                .unwrap()
        };
        for invalid in [
            "derelict",
            "malis",
            "CRUX",
            "team#02",
            "team#0227",
            "2",
            "team#256",
        ] {
            fill(invalid);
        }
        tx.send(RuntimeCommand::RunWave).unwrap();
        sync().await;
        assert_eq!(*state.core_items.read(), before);
        assert!(state.team_items.is_empty());
        assert_eq!(state.wave.load(Ordering::Relaxed), 2);
        assert_eq!(*state.wave_time.read(), 3712.);
        assert_eq!(state.game_stats.read().waves_lasted, 0);
        fill("crux");
        fill("team#227");
        sync().await;
        assert_eq!(*state.core_items.read(), before);
        assert_eq!(*state.team_items.get(&2).unwrap(), vec![13000; 22]);
        assert_eq!(*state.team_items.get(&227).unwrap(), vec![2000; 22]);
        tx.send(RuntimeCommand::FillItems(None)).unwrap();
        sync().await;
        assert_eq!(*state.core_items.read(), vec![4000; 22]);
        assert!(state.game_stats.read().core_item_count.is_empty());
        state.stop_hosting();
        *state.core_items.write() = before.clone();
        tx.send(RuntimeCommand::RunWave).unwrap();
        tx.send(RuntimeCommand::FillItems(None)).unwrap();
        sync().await;
        assert_eq!(*state.core_items.read(), before);
        assert_eq!(state.wave.load(Ordering::Relaxed), 2);
    }

    fn wave_unit(id: i32, team: u8) -> EnemyUnit {
        EnemyUnit {
            id,
            unit_type: 0,
            entity_class: 0,
            team,
            x: 50.0,
            y: 0.0,
            rotation: 0.0,
            health: 100.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            velocity_x: 0.0,
            velocity_y: 0.0,
            elevation: 0.0,
            payloads: Vec::new(),
            flag: 0.0,
            items: Vec::new(),
            mine_progress: 0.0,
            attack_reload: 0.0,
            secondary_attack_reload: 0.0,
            tertiary_attack_reload: 0.0,
            quaternary_attack_reload: 0.0,
            move_speed: 1.0,
            attack_damage: 1.0,
            attack_reload_time: 1.0,
            attack_range: 1.0,
            authority: UnitAuthority::DefaultAi,
            build_plans: Vec::new(),
            update_building: true,
            missile_retarget: 0.0,
            missile_target: None,
            missile_shooter: None,
            missile_intent: None,
            navanax_emp_reload: [0.0; 2],
            navanax_emp_side: [false; 2],
            navanax_lasers: Default::default(),
            missile_source_position: None,
            missile_source_generation: None,
            spawned_by_core: false,
            missile_time: 0.0,
            status_agg: None,
            mech_base_rotation: None,
            tether: None,
            ability_runtime: None,
            ability_data: Vec::new(),
            drown_progress: 0.0,
            restored_activity: None,
            stored_order: None,
        }
    }

    fn survival_rules() -> crate::network::units::WaveRules {
        crate::network::units::WaveRules {
            wave_team: 2,
            waves_enabled: true,
            wave_timer: true,
            ..crate::network::units::WaveRules::default()
        }
    }

    fn sandbox_rules() -> crate::network::units::WaveRules {
        crate::network::units::WaveRules {
            infinite_resources: true,
            wave_timer: false,
            ..survival_rules()
        }
    }

    /// Deterministic Survival -> Pvp -> Sandbox -> Attack hop sequence: every
    /// hop must leave the world internally consistent (no stale game-over, no
    /// frozen wave-team ghosts in modes without enemy simulation, spawn set
    /// matching the mode, AI plan caches reset).
    #[test]
    fn mode_switch_hop_sequence_keeps_world_invariants() {
        let world = test_world();
        *world.wave_rules.write() = survival_rules();
        // Wave-team ghosts plus a player-team factory unit.
        for id in [10, 11, 12] {
            let unit = wave_unit(id, 2);
            world.enemies.insert(id, unit);
            world.register_unit_group(id);
        }
        let friendly = wave_unit(20, 1);
        world.enemies.insert(20, friendly);
        world.register_unit_group(20);
        world.projectiles.insert(
            30,
            crate::network::world::Projectile {
                target_id: -1,
                shooter_id: -1,
                team: 2,
                bullet_id: 6,
                damage: 10.0,
                splash_damage: 0.0,
                splash_radius: 0.0,
                status_effect: -1,
                status_duration: 0.0,
                pierce_units: 0,
                pierce_buildings: 0,
                homing_range: 0.0,
                homing_power: 0.0,
                homing_delay: -1.0,
                collides_air: true,
                collides_ground: true,
                heals: false,
                enemy_target_position: None,
                enemy_target_core: false,
                apply_direct_on_impact: true,
                armor_multiplier: 1.0,
                remaining_ticks: 1.0,
                total_ticks: 1.0,
                source_x: 0.0,
                source_y: 0.0,
                target_x: 0.0,
                target_y: 0.0,
                lifetime_scale: 1.0,
                source_position: None,
                damage_interval: None,
                damage_timer: 0.0,
                motion: None,
                collided: Vec::new(),
                aim_x: -1.0,
                aim_y: -1.0,
            },
        );
        // A finished previous game must not leak into the next mode.
        world.game_state.game_over.store(true, Ordering::Relaxed);
        world.game_state.game_stats.write().waves_lasted = 7;
        // Stale Attack-mode spawns (wave-team core) from a previous Attack
        // session and a populated AI rebuild cache.
        *world.enemy_spawns.write() = vec![(5, 5), (6, 6)];
        world.strategy.bases.lock().insert(2, Default::default());
        world
            .game_state
            .extras
            .builders
            .insert(20, Default::default());
        let base_spawns = vec![(5, 5)];

        // --- Hop 1: Survival -> Pvp ---
        let removed = apply_mode_switch_world_state(
            &world,
            GameMode::Pvp,
            survival_rules(),
            base_spawns.clone(),
        );
        assert_eq!(removed, 3, "all wave-team units leave with the old game");
        assert!(world.enemies.contains_key(&20), "player-team units stay");
        assert_eq!(
            world.game_state.enemies_count.load(Ordering::Relaxed),
            hostile_unit_count(&world)
        );
        assert_eq!(hostile_unit_count(&world), 0);
        assert!(world.projectiles.is_empty(), "in-flight damage is dropped");
        assert!(!world.game_state.game_over.load(Ordering::Relaxed));
        assert_eq!(world.game_state.game_stats.read().waves_lasted, 0);
        assert!(world.strategy.bases.lock().is_empty());
        assert!(world.game_state.extras.builders.is_empty());
        assert_eq!(*world.enemy_spawns.read(), base_spawns);
        assert!(matches!(*world.game_state.mode.read(), GameMode::Pvp));

        // --- Hop 2: Pvp -> Sandbox ---
        let removed = apply_mode_switch_world_state(
            &world,
            GameMode::Sandbox,
            sandbox_rules(),
            base_spawns.clone(),
        );
        assert_eq!(removed, 0, "no wave-team units remain to remove");
        assert!(!world.game_state.game_over.load(Ordering::Relaxed));
        assert!(
            world.wave_rules.read().infinite_resources,
            "sandbox preset applies infinite resources"
        );

        // --- Hop 3: Sandbox -> Attack ---
        // Attack gains the wave team's core as an extra spawn point.
        let enemy_core = vec![crate::engine::world_stream::NetworkBuilding {
            modifiers: Default::default(),
            revision: 0,
            position: (9 << 16) | 9,
            block: 344,
            health: 100.0,
            team: 2,
            rotation: 0,
            inventory: Vec::new(),
            power_links: Vec::new(),
            power_status: 0.0,
            liquids: Vec::new(),
            enabled: true,
            extra_data: Vec::new(),
        }];
        let attack_spawns =
            mode_enemy_spawns(base_spawns.clone(), &enemy_core, GameMode::Attack, 2);
        assert_eq!(
            attack_spawns,
            vec![(5, 5), (9, 9)],
            "entering Attack adds the wave team's core spawn"
        );
        let mut next_rules = survival_rules();
        next_rules.attack_mode = true;
        next_rules.waves_spawn_at_cores = true;
        crate::network::world::register_team_core(
            &world,
            next_rules.wave_team,
            crate::network::world::TeamCore {
                position: (9 << 16) | 9,
                block: 344,
                health: 100.,
                max_health: 100.,
            },
        );
        apply_mode_switch_world_state(&world, GameMode::Attack, next_rules, base_spawns.clone());
        assert_eq!(*world.enemy_spawns.read(), base_spawns);
        let anchors = crate::network::units::console_spawns(&world, &world.wave_rules.read());
        assert_eq!(anchors, attack_spawns);
        assert_eq!(anchors.len(), base_spawns.len() + 1);

        // --- Hop 4: Attack -> Survival ---
        apply_mode_switch_world_state(
            &world,
            GameMode::Survival,
            survival_rules(),
            base_spawns.clone(),
        );
        assert_eq!(
            *world.enemy_spawns.read(),
            base_spawns,
            "leaving Attack drops the wave-team-core spawn point"
        );
        assert!(!world.game_state.game_over.load(Ordering::Relaxed));
        assert!(matches!(*world.game_state.mode.read(), GameMode::Survival));
    }

    #[test]
    fn mode_enemy_spawns_match_fresh_host_behaviour() {
        // Non-Attack modes keep exactly the map overlay spawns.
        let base = vec![(1, 2)];
        assert_eq!(
            mode_enemy_spawns(base.clone(), &[], GameMode::Survival, 2),
            base
        );
        assert_eq!(mode_enemy_spawns(base.clone(), &[], GameMode::Pvp, 2), base);
        assert_eq!(
            mode_enemy_spawns(base.clone(), &[], GameMode::Sandbox, 2),
            base
        );
        assert_eq!(
            mode_enemy_spawns(base.clone(), &[], GameMode::Attack, 2),
            base
        );
        // Attack adds the wave team's core positions, deduplicated.
        let cores = vec![crate::engine::world_stream::NetworkBuilding {
            modifiers: Default::default(),
            revision: 0,
            position: (9 << 16) | 9,
            block: 344,
            health: 100.0,
            team: 2,
            rotation: 0,
            inventory: Vec::new(),
            power_links: Vec::new(),
            power_status: 0.0,
            liquids: Vec::new(),
            enabled: true,
            extra_data: Vec::new(),
        }];
        let spawns = mode_enemy_spawns(vec![], &cores, GameMode::Attack, 2);
        assert_eq!(spawns, vec![(9, 9)]);
        // A different wave team's core is not used as an Attack spawn.
        let spawns = mode_enemy_spawns(vec![], &cores, GameMode::Attack, 3);
        assert!(spawns.is_empty());
    }
}
