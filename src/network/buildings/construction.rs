//! Building construction lifecycle: build plans, requirements/refund,
//! footprint helpers and the build/break scheduler + finish envelopes.
//! The listener adapter re-exports these through crate::network::listener::*.

pub(crate) mod cores;
mod dismantle;
mod player;
mod queue;
pub(crate) use queue::player_turn;
pub(crate) mod replacement;
mod resources;
pub(crate) mod sites;
pub(crate) mod terrain;
pub(crate) mod work;

use crate::network::codec::Writes;
use crate::network::economy::*;
use crate::network::protocol::*;
use crate::network::simulation::statistics::build_end;
use crate::network::units::*;
use crate::network::world::*;

use crate::network::economy::inventory::items_for_team;

use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use crate::network::decoders::BuildPlan;
use tracing::{debug, info, warn};

use crate::network::buildings::placement as building_placement;
use crate::network::buildings::plans::sync_unit_build_plans;
use crate::network::combat::enemy::reregister_team_core;
use crate::network::combat::unit_combat::invalidate_navigation_for_block;
use crate::network::economy::inventory::owner_items_mut;
use crate::network::units::unit_orders::unit_has_place_plan;
use crate::network::units::unit_orders::{unit_construction_work, unit_within_build_range};
use crate::network::wire::auth::{actor_action_allowed, player_team};
use crate::network::wire::encode::frame_generated_packet;
use crate::network::wire::persistence::{
    encode_construct_finish, outbound_typeio_object, valid_build_position, write_builder_ref,
};
use crate::network::wire::tile_config::broadcast_placement_power_configs;
use crate::state::game_state::GameState;
use dashmap::DashMap;
use std::time::Instant;

/// Last accept-to-enqueue sample for a sandbox break. Tests read this;
/// production only traces (off by default).
#[derive(Clone, Debug, Default)]
pub(crate) struct BreakTiming {
    pub plan_seen: Option<Instant>,
    pub finish_entered: Option<Instant>,
    pub finish_enqueued: Option<Instant>,
    pub rejected_snapshots: u32,
}

static BREAK_TIMING: parking_lot::Mutex<BreakTiming> = parking_lot::Mutex::new(BreakTiming {
    plan_seen: None,
    finish_entered: None,
    finish_enqueued: None,
    rejected_snapshots: 0,
});

pub(crate) fn reset_break_timing() {
    *BREAK_TIMING.lock() = BreakTiming::default();
}

pub(crate) fn last_break_timing() -> BreakTiming {
    BREAK_TIMING.lock().clone()
}

pub(crate) fn record_break_plan_seen() {
    let now = Instant::now();
    let mut sample = BREAK_TIMING.lock();
    if sample.plan_seen.is_none() {
        sample.plan_seen = Some(now);
    }
    tracing::trace!(target: "oxide::break_timing", "break plan seen");
}

pub(crate) fn record_snapshot_rejected() {
    BREAK_TIMING.lock().rejected_snapshots += 1;
    tracing::trace!(target: "oxide::break_timing", "client snapshot rejected");
}

fn record_finish_entered() {
    BREAK_TIMING.lock().finish_entered = Some(Instant::now());
    tracing::trace!(target: "oxide::break_timing", "finish_pending_break entered");
}

fn record_finish_enqueued() {
    BREAK_TIMING.lock().finish_enqueued = Some(Instant::now());
    tracing::trace!(target: "oxide::break_timing", "DeconstructFinish enqueued");
}

/// Only the global infinite-resources flag immediately finishes a live
/// ConstructBuild. A team with free materials still works at its normal rate.
fn construction_is_instant(world: &DynamicWorld) -> bool {
    work::unrestricted(world)
}

/// Official `ConstructBlock` content ids: `build1`..`build16` are 5..=20.
pub(crate) fn is_construct_block(block: i16) -> bool {
    (5..=20).contains(&block)
}

/// `ConstructBlock.get(size)` — `buildN` id is `4 + size` (159.7 content.json).
pub(crate) fn construct_block_id(target: i16) -> i16 {
    4 + i16::from(crate::game::content::block_size(target).clamp(1, 16))
}

/// Vanilla `setConstruct`: keep `previous` only when it shares the ConstructBlock size.
fn construct_previous_id(previous: i16, current: i16) -> i16 {
    if previous > 0
        && crate::game::content::block_size(previous) == crate::game::content::block_size(current)
    {
        previous
    } else {
        0
    }
}

fn construct_items_left(current: i16, progress: f32, build_cost_multiplier: f32) -> Vec<f32> {
    let requirements = crate::game::content::block_requirements(current);
    if requirements.is_empty() {
        return Vec::new();
    }
    let left = (1.0 - progress.clamp(0.0, 1.0)).max(0.0);
    let mut accum = Vec::with_capacity(requirements.len() * 3);
    for (_item, amount) in requirements {
        accum.push(0.0);
        accum.push(0.0);
        accum.push(
            (*amount as f32 * build_cost_multiplier.max(0.0) * left)
                .round()
                .max(0.0),
        );
    }
    accum
}

/// Authoritative ConstructBlock tile so `writeSync`, late joiners and a
/// hot-swap restream replay the same ghost the 159.7 client draws
/// (`ConstructBuild.draw` uses `progress` / `previous` / `current`).
fn upsert_construct_tile(
    world: &DynamicWorld,
    pending: &PendingBuild,
    previous: i16,
    progress: f32,
) {
    install_construct(world, &work::Site::from(pending), previous, progress);
}

impl From<&PendingBuild> for work::Site {
    fn from(p: &PendingBuild) -> Self {
        Self {
            position: p.position,
            block: p.block,
            rotation: p.rotation,
            team: p.team,
            occupied: p.occupied.clone(),
            config: p.config.clone(),
        }
    }
}

/// Old checkpoints may contain queued requests without materialized sites.
/// A save or join must not mutate tile state or advance building identities.
pub(crate) fn pending_tile_snapshot(world: &DynamicWorld, p: &PendingBuild) -> DynamicTile {
    construct_tile(
        world,
        &work::Site::from(p),
        p.previous_block,
        pending_construct_progress(world, p),
    )
}

fn construct_tile(
    world: &DynamicWorld,
    pending: &work::Site,
    previous: i16,
    progress: f32,
) -> DynamicTile {
    let progress = progress.clamp(0.0, 1.0);
    let previous = construct_previous_id(previous, pending.block);
    let construct = construct_block_id(pending.block);
    let cost_mult = world.wave_rules.read().build_cost_multiplier.max(0.0);
    DynamicTile {
        position: pending.position,
        block: construct,
        rotation: pending.rotation % 4,
        team: pending.team,
        config: pending.config.clone(),
        occupied: pending.occupied.clone(),
        health: crate::game::content::block_health(construct).max(1.0),
        production_progress: progress,
        stored_item: previous,
        stored_amount: i32::from(pending.block),
        payload_accum: construct_items_left(pending.block, progress, cost_mult),
        modifiers: crate::game::building::BuildingModifiers {
            site_cost_multiplier: Some(cost_mult),
            ..Default::default()
        },
        ..DynamicTile::default()
    }
}

impl DynamicTile {
    /// A site keeps the solidity of both the previous and proposed block.
    /// In particular a door under construction uses its block's static
    /// flag, without the closed-state collision of a finished door.
    pub(crate) fn check_solid(&self) -> bool {
        use crate::game::content::{block_navigation, building_check_solid};
        if is_construct_block(self.block) {
            block_navigation(self.stored_item).solid
                || i16::try_from(self.stored_amount).is_ok_and(|id| block_navigation(id).solid)
        } else {
            building_check_solid(self.block, self.door_open)
        }
    }
}

fn install_construct(world: &DynamicWorld, pending: &work::Site, previous: i16, progress: f32) {
    let mut tile = construct_tile(world, pending, previous, progress);
    replacement::clear_covered(world, &pending.occupied);
    tile.generation = crate::network::world::next_building_generation();
    let construct = tile.block;
    if tile.check_solid() {
        world.navigation_revision.fetch_add(1, Ordering::Relaxed);
    }
    world.tiles.insert(pending.position, tile);
    terrain::block_changed(world, &pending.occupied, construct);
    for cell in &pending.occupied {
        world.tile_footprint.insert(*cell, pending.position);
    }
    world.persistence_dirty.store(true, Ordering::Relaxed);
}

fn sync_construct_tile_progress(world: &DynamicWorld, position: i32, current: i16, progress: f32) {
    let progress = progress.clamp(0.0, 1.0);
    if let Some(mut tile) = world.tiles.get_mut(&position) {
        if is_construct_block(tile.block) {
            tile.production_progress = progress;
            tile.stored_amount = i32::from(current);
            world.persistence_dirty.store(true, Ordering::Relaxed);
        }
    }
}

fn remove_construct_tile(world: &DynamicWorld, position: i32, occupied: &[i32]) {
    let is_construct = world
        .tiles
        .get(&position)
        .is_some_and(|tile| is_construct_block(tile.block));
    if !is_construct {
        return;
    }
    if let Some((_, site)) = world.tiles.remove(&position) {
        if site.check_solid() {
            world.navigation_revision.fetch_add(1, Ordering::Relaxed);
        }
    }
    replacement::mark_vacant(world, occupied);
    terrain::block_changed(world, occupied, 0);
    for cell in occupied {
        world.tile_footprint.remove(cell);
    }
}

/// A map and the tile identities it contains. The stream can be reused
/// when changing maps for all connected players.
pub(crate) struct WorldProjection {
    pub template: Arc<Vec<u8>>,
    pub map: Arc<StreamMap>,
}

pub fn network_template_with_plans(world: &DynamicWorld) -> std::io::Result<Arc<Vec<u8>>> {
    Ok(project_world(world)?.template)
}

pub(crate) fn project_world(world: &DynamicWorld) -> std::io::Result<WorldProjection> {
    let rules = world.wave_rules.read().clone();
    project_with_rules(world, &rules)
}

pub(crate) fn network_template_with_plans_and_rules(
    world: &DynamicWorld,
    rules: &crate::network::units::WaveRules,
) -> std::io::Result<Arc<Vec<u8>>> {
    Ok(project_with_rules(world, rules)?.template)
}

/// Read-only projection. Host changes can already hold the persistence
/// mutex and block codecs can access other buildings.
fn project_with_rules(
    world: &DynamicWorld,
    rules: &crate::network::units::WaveRules,
) -> std::io::Result<WorldProjection> {
    let (map, baseline) = crate::engine::save_io::network_map(world)?;
    let mut plans = world.team_build_plans.read().clone();
    // Validate the finished stream against the wire representation.
    // Empty and private configs are still meaningful to live rebuilds.
    for plan in plans.teams.iter_mut().flat_map(|team| &mut team.plans) {
        let config = plan.wire_config();
        if config != plan.config {
            plan.config = config.to_vec();
        }
    }
    let discovery = crate::network::fog::capture(world, rules)?;
    let markers = world.strategy.markers.read().as_ref().map(|m| m.encode());
    let template = crate::engine::world_stream::replace_team_state(
        &world.network_template,
        &plans,
        markers,
        Some(map),
        Some(rules),
        |raw| crate::engine::world_stream::exploration::replace(raw, discovery.as_deref()),
    )?;
    Ok(WorldProjection {
        template: Arc::new(template),
        map: Arc::new(baseline),
    })
}

/// Mirrors the official `TeamData.plans.addFirst` when a construction begins
/// (BuildingComp.java:364): the ghost plan is visible to every client until
/// the build completes or the tile is broken. Plans belong to the PLACING
/// player's team (PvP ghost plans render in the team color; survival/attack
/// is team 1).
pub(crate) fn add_team_plan(
    world: &DynamicWorld,
    team: u8,
    plan: crate::engine::typeio::TeamBlockPlan,
) {
    let mut plans = world.team_build_plans.write();
    let teams = &mut plans.teams;
    if let Some(entry) = teams.iter_mut().find(|entry| entry.team == i32::from(team)) {
        entry.plans.retain(|b| b.x != plan.x || b.y != plan.y);
        entry.plans.insert(0, plan);
    } else {
        teams.push(crate::engine::typeio::TeamPlans {
            team: i32::from(team),
            plans: vec![plan],
        });
    }
    drop(plans);
    world.persistence_dirty.store(true, Ordering::Relaxed);
}

/// Removes the ghost plan at (x, y) from `team`'s plan list and reports
/// whether anything was removed. Pure (lock-free) so the team-scoped deletion
/// rule is directly unit-testable.
pub(crate) fn remove_team_plan_from(
    blocks: &mut crate::engine::typeio::TeamBlocks,
    team: u8,
    x: i16,
    y: i16,
) -> bool {
    let Some(entry) = blocks
        .teams
        .iter_mut()
        .find(|entry| entry.team == i32::from(team))
    else {
        return false;
    };
    let before = entry.plans.len();
    entry.plans.retain(|plan| !(plan.x == x && plan.y == y));
    entry.plans.len() != before
}

/// Player deletion and breaking refer to a single plan anchor. Placement
/// has a separate overlap check that can retire several blueprints.
pub(crate) fn remove_team_plan(world: &DynamicWorld, team: u8, x: i16, y: i16) {
    let mut plans = world.team_build_plans.write();
    let removed = remove_team_plan_from(&mut plans, team, x, y);
    drop(plans);
    if removed {
        super::plans::clear_marker(world, team, x, y);
        world.persistence_dirty.store(true, Ordering::Relaxed);
    }
}

/// Only the currently controlled builder can lead another worker.
/// Queued orders outside the pilot's range are inactive.
pub(crate) fn active_player_plan(
    world: &DynamicWorld,
    team: u8,
    pilot: &SessionPlayer,
) -> Option<UnitBuildPlan> {
    if player_team(world, pilot) != team
        || (pilot.controlled_unit == ControlledUnit::Core
            && world.players.get(&pilot.unit_id).is_some_and(|p| p.dead))
    {
        return None;
    }
    let body = player::Builder::resolve(world, pilot, team)?;
    let plan = {
        let queue = world.strategy.player_plans.get(&pilot.unit_id)?;
        if queue.player != pilot.id
            || queue.team != team
            || !queue.updating
            || queue.body != session_builder_ref(pilot)
        {
            return None;
        }
        queue.plans.first()?.clone()
    };
    (construction_is_instant(world) || body.distance(&plan).1).then_some(plan)
}

/// BuilderAI observes the player group. A build tower limits its check
/// to its own team. In either case a paused or queued order is inert.
pub(crate) fn competing_break(world: &DynamicWorld, team: Option<u8>, position: i32) -> bool {
    if world.strategy.player_plans.is_empty() {
        return false;
    }
    let pilots: Vec<_> = world
        .player_sessions
        .iter()
        .map(|entry| entry.clone())
        .collect();
    pilots.iter().any(|pilot| {
        let owner = team.unwrap_or_else(|| player_team(world, pilot));
        active_player_plan(world, owner, pilot)
            .is_some_and(|p| p.breaking && p.position == position)
    })
}

pub(crate) fn apply_build_plans(
    player: &mut SessionPlayer,
    plans: &[BuildPlan],
    world: &Arc<DynamicWorld>,
    out: &dyn crate::network::outbound::FrameEmit,
    admin: &crate::state::administration::Administration,
    update_building: bool,
) -> std::io::Result<()> {
    let _persistence_guard = world.persistence_lock.lock();
    let tower = if let ControlledUnit::Building(pos) = player.controlled_unit {
        let Some(t) = super::build_tower::pilot(world, pos, player) else {
            return Ok(());
        };
        Some(t)
    } else {
        None
    };
    player.building = update_building;
    let current: HashSet<_> = plans
        .iter()
        .map(|plan| (plan.breaking, plan.position, plan.block))
        .collect();
    player.active_plans.retain(|key| current.contains(key));
    // ClientSnapshot carries at most 20 plans. Aborting every pending that
    // is not in that window (BeginPlace then the next 20, or a long conveyor
    // line) RemoveTile+BeginPlace storms the outbound queue and spikes ping.
    // Official clearBuilding only empties the unit queue; Q is an empty
    // snapshot. Drop this player's pendings only then.
    if current.is_empty() {
        abort_dropped_player_plans(world, player, &current, out)?;
    }
    let team = player_team(world, player);
    let mut accepted = Vec::with_capacity(plans.len());
    for plan in plans {
        if tower
            .as_ref()
            .is_some_and(|t| t.position == plan.position || t.occupied.contains(&plan.position))
        {
            continue;
        }
        if !valid_build_position(world, plan.position)
            || (!plan.breaking && !(1..447).contains(&plan.block))
        {
            continue;
        }
        if !replacement::pending(world, team, plan) {
            player
                .active_plans
                .remove(&(plan.breaking, plan.position, plan.block));
            if !plan.breaking {
                remove_team_plan(
                    world,
                    team,
                    (plan.position >> 16) as i16,
                    plan.position as i16,
                );
            }
            continue;
        }
        // Official InputHandler.build/beginBreak run
        // `admins.allowAction(player, ActionType.placeBlock/breakBlock)`
        // before any plan is accepted (P0-4). The action carries the packed
        // tile and the requested block for filter context.
        let action_allowed = actor_action_allowed(
            admin,
            player,
            if plan.breaking {
                crate::state::administration::ActionType::BreakBlock
            } else {
                crate::state::administration::ActionType::PlaceBlock
            },
            Some(plan.position),
            Some(plan.block),
            None,
        );
        if !action_allowed {
            // M5: official NetServer.clientSnapshot sends
            // `Call.removeQueueBlock(con, x, y, breaking)` and records the
            // plan in rejectedRequests when allowAction rejects it (JAR
            // bytecode offsets 550-586).
            {
                let mut payload = Vec::new();
                crate::network::codec::Writes::write_i(
                    &mut payload,
                    (plan.position >> 16) as i16 as i32,
                )
                .ok();
                crate::network::codec::Writes::write_i(&mut payload, plan.position as i16 as i32)
                    .ok();
                crate::network::codec::Writes::write_bool(&mut payload, plan.breaking).ok();
                if let Ok(frame) =
                    frame_generated_packet(REMOVE_QUEUE_BLOCK_PACKET_ID, &payload, false)
                {
                    out.enqueue_to(connection_for_player(player.id), frame, true);
                }
            }
            continue;
        }

        accepted.push(plan.clone());
    }
    sync_unit_build_plans(world, player, &accepted, update_building, None);
    if world.player_sessions.contains_key(&player.unit_id) {
        queue::receive(world, player, team, accepted, update_building);
        return Ok(());
    }
    // A synchronous operation without a session has no future updates
    // from a player controller. It can only start a site right now.
    apply_authorized(world, player, &accepted, out, update_building)
}

fn apply_authorized(
    world: &DynamicWorld,
    player: &mut SessionPlayer,
    plans: &[BuildPlan],
    out: &dyn crate::network::outbound::FrameEmit,
    update_building: bool,
) -> std::io::Result<()> {
    let team = player_team(world, player);
    let body = player::Builder::resolve(world, player, team);
    let unlimited = construction_is_instant(world);
    for plan in plans {
        let key = (plan.breaking, plan.position, plan.block);
        if !plan.breaking && !sites::unlocked(world, team, plan.block) {
            continue;
        }
        if !update_building || !body.is_some_and(|body| unlimited || body.reaches(plan.position)) {
            continue;
        }
        if !plan.breaking && crate::game::content::block_placement(plan.block).instant_build {
            if work::valid(world, team, plan)
                && !work::occupied_by_ground_unit(world, plan.position, plan.block)
            {
                terrain::place(world, out, session_builder_ref(player), team, plan)?;
            }
            continue;
        }
        if plan.breaking {
            // BuilderComp works the existing ConstructBuild backwards. A
            // second BeginBreak would replace it and reset its progress.
            if let Some(mut pending) = pending_build_covering(world, plan.position) {
                if pending.team != team {
                    continue;
                }
                // Unpaid overlays in older checkpoints can have a pending
                // record but still expose the previous building. There is
                // no ConstructBuild to work backwards in that case.
                let has_construct = world
                    .tiles
                    .get(&pending.position)
                    .is_some_and(|tile| is_construct_block(tile.block));
                if !has_construct
                    || construction_is_instant(world)
                    || pending_construct_progress(world, &pending) <= 0.0
                {
                    pending.builder = player.clone();
                    abort_pending_construct(
                        world,
                        out,
                        session_builder_ref(&pending.builder),
                        pending,
                    )?;
                } else {
                    player.active_plans.insert(key);
                    pending.builder = player.clone();
                    pending.last_seen = Instant::now();
                    pending.activity = BuildActivity::Deconstruct;
                    pending.applied_assist = pending.assist_progress;
                    world.pending_builds.insert(pending.position, pending);
                }
                continue;
            }
            if let Some(mut pending) = world.pending_breaks.iter_mut().find(|pending| {
                pending.position == plan.position || pending.occupied.contains(&plan.position)
            }) {
                if pending.team == team {
                    player.active_plans.insert(key);
                    pending.last_seen = Instant::now();
                    pending.builder = player.clone();
                }
                continue;
            }
            let mut removed_block = effective_block(world, plan.position);
            if removed_block != 0 {
                if !replacement::break_allowed(world, team, plan.position) {
                    continue;
                }
                let dynamic = dynamic_at(world, plan.position);
                let mut resumed = false;
                if let Some(t) = dynamic.as_ref().filter(|t| is_construct_block(t.block)) {
                    let Ok(target) = i16::try_from(t.stored_amount) else {
                        continue;
                    };
                    if t.team != team
                        || !(1..447).contains(&target)
                        || construct_block_id(target) != t.block
                    {
                        continue;
                    }
                    removed_block = target;
                    resumed = true;
                }
                let origin = dynamic
                    .as_ref()
                    .map_or_else(|| base_origin(world, plan.position), |tile| tile.position);
                let occupied = dynamic.as_ref().map_or_else(
                    || {
                        block_footprint(world, origin, removed_block)
                            .unwrap_or_else(|| vec![origin])
                    },
                    |tile| tile.occupied.clone(),
                );
                let pending = PendingBreak {
                    position: origin,
                    block: removed_block,
                    occupied,
                    dynamic: dynamic.is_some_and(|tile| tile.block != 0),
                    team: player_team(world, player),
                    builder: player.clone(),
                    last_seen: std::time::Instant::now(),
                    remaining_ticks: 0.0,
                };
                world.pending_breaks.insert(origin, pending.clone());
                // Official Build.beginBreak always creates a ConstructBlock on
                // the client before deconstructFinish. Skipping it leaves the
                // local plan/beam stuck with no ConstructBuild to complete.
                if !resumed {
                    let payload =
                        encode_begin_break(session_builder_ref(player), pending.team, origin)?;
                    out.broadcast_critical(frame_generated_packet(
                        BEGIN_BREAK_PACKET_ID,
                        &payload,
                        false,
                    )?);
                }
                record_break_plan_seen();
                if construction_is_instant(world)
                    || crate::game::content::block_stats(pending.block).instant_deconstruct
                {
                    if let Err(err) = finish_pending_break(world, out, pending) {
                        warn!("Could not finish instant sandbox deconstruction: {}", err);
                    }
                    continue;
                }
                schedule_break(world, &pending);
                // A break removes the ghost plan of the block being destroyed
                // (official InputHandler iterates `player.team().data().plans`).
                remove_team_plan(
                    world,
                    player_team(world, player),
                    (plan.position >> 16) as i16,
                    plan.position as i16,
                );
                player.active_plans.insert(key);
            }
        } else if let Some(mut pending) = world.pending_builds.get_mut(&plan.position) {
            if pending.team == team && pending.block == plan.block {
                player.active_plans.insert(key);
                pending.rotation = plan.rotation % 4;
                pending.config = plan.config.clone();
                pending.last_seen = Instant::now();
                pending.builder = player.clone();
                pending.activity = BuildActivity::Place;
                drop(pending);
                if let Some(mut tile) = world.tiles.get_mut(&plan.position) {
                    if is_construct_block(tile.block) {
                        tile.rotation = plan.rotation % 4;
                        tile.config = plan.config.clone();
                    }
                }
            }
        } else if sites::visible(world, team, plan.block) {
            if player::resume(world, player, team, plan) {
                player.active_plans.insert(key);
                continue;
            }
            let Some(occupied) = block_footprint(world, plan.position, plan.block) else {
                continue;
            };
            // The plan belongs to the PLACING PLAYER'S team (official
            // `TeamData.plans`); the finished tile, the consumed build cost
            // and the ghost plan all use this team (survival/attack == 1).
            let placing_team = player_team(world, player);
            if !sites::terrain(
                world,
                placing_team,
                plan.block,
                plan.position,
                plan.rotation % 4,
                &occupied,
            ) {
                continue;
            }
            let team_building_count = live_team_building_count(world, placing_team, plan.block);
            if world.wave_rules.read().is_over_placement_limit(
                plan.block,
                team_building_count,
                placing_team,
            ) {
                debug!(
                    "Rejected block {} placement: team {} is at or over placement limit (count {})",
                    plan.block, placing_team, team_building_count
                );
                continue;
            }
            if placement_blocked_by_cores(world, plan.position, plan.block, placing_team) {
                debug!(
                    "Rejected block {} placement: enemy core protection / placeRangeCheck",
                    plan.block
                );
                continue;
            }
            // The 160.5 queue can contain noncanonical directions. Compare
            // and broadcast the signed request, store a quadrant on the tile.
            let rotation = plan.rotation;
            if !replacement::fits(
                world,
                placing_team,
                plan.position,
                plan.block,
                rotation,
                &occupied,
            ) {
                continue;
            }
            if work::occupied_by_ground_unit(world, plan.position, plan.block) {
                continue;
            }
            if replacement::reuse(
                world,
                out,
                session_builder_ref(player),
                placing_team,
                plan.position,
                plan.block,
                rotation,
            )? {
                continue;
            }
            if !player::stocked(world, placing_team, plan.block, &world.wave_rules.read()) {
                continue;
            }
            let previous_block = effective_block(world, plan.position);
            let sub_size = crate::game::content::block_size(plan.block);
            let prev_size = crate::game::content::block_size(previous_block);
            let previous = if prev_size == sub_size {
                previous_block
            } else {
                0
            };
            let pending = PendingBuild {
                position: plan.position,
                block: plan.block,
                previous_block: previous,
                rotation: rotation % 4,
                config: plan.config.clone(),
                occupied,
                team: placing_team,
                builder: player.clone(),
                last_seen: std::time::Instant::now(),
                assist_progress: 0.0,
                remaining_ticks: 0.0,
                activity: crate::network::world::BuildActivity::Place,
                applied_assist: 0.0,
            };
            world.pending_builds.insert(plan.position, pending.clone());
            // Official Build.beginPlace always places a ConstructBlock, even
            // when infinite resources finish it the same tick. The client
            // BuilderComp waits for that tile; ConstructFinish alone leaves
            // the build beam stuck on a plan that never initializes.
            let payload = encode_begin_place_for_unit(
                session_builder_ref(player),
                plan.position,
                plan.block,
                rotation,
                placing_team,
                &[0],
            )?;
            out.broadcast_critical(frame_generated_packet(
                BEGIN_PLACE_PACKET_ID,
                &payload,
                false,
            )?);
            if construction_is_instant(world)
                || crate::game::content::block_placement(plan.block).instant_build
            {
                if let Err(err) = finish_pending_build(world, out, pending) {
                    warn!("Could not finish instant sandbox placement: {}", err);
                }
                continue;
            }
            schedule_build(world, &pending);
            upsert_construct_tile(world, &pending, pending.previous_block, 0.0);
            // The official server mirrors every started construction into the
            // team's live build plans so all clients render the ghost.
            add_team_plan(
                world,
                placing_team,
                crate::engine::typeio::TeamBlockPlan {
                    x: (plan.position >> 16) as i16,
                    y: plan.position as i16,
                    rotation: i16::from(rotation % 4),
                    block: plan.block,
                    config: plan.config.clone(),
                },
            );
            player.active_plans.insert(key);
        }
    }
    Ok(())
}

fn snapshot_covers_break(
    current: &HashSet<(bool, i32, i16)>,
    origin: i32,
    occupied: &[i32],
) -> bool {
    current.iter().any(|(breaking, position, _block)| {
        *breaking && (*position == origin || occupied.contains(position))
    })
}

fn another_worker_has_place(
    world: &DynamicWorld,
    except_player_id: i32,
    position: i32,
    block: i16,
) -> bool {
    world.player_sessions.iter().any(|session| {
        session.id != except_player_id && session.active_plans.contains(&(false, position, block))
    }) || world
        .enemies
        .iter()
        .any(|unit| unit.update_building && unit_has_place_plan(&unit, position))
}

fn another_worker_has_break(
    world: &DynamicWorld,
    except_player_id: i32,
    origin: i32,
    occupied: &[i32],
) -> bool {
    world.player_sessions.iter().any(|session| {
        session.id != except_player_id
            && session.active_plans.iter().any(|(breaking, position, _)| {
                *breaking && (*position == origin || occupied.contains(position))
            })
    }) || world.enemies.iter().any(|unit| {
        unit.update_building
            && unit.build_plans.iter().any(|plan| {
                plan.breaking && (plan.position == origin || occupied.contains(&plan.position))
            })
    })
}

/// Origin pending construct whose footprint covers `position`.
fn pending_build_covering(world: &DynamicWorld, position: i32) -> Option<PendingBuild> {
    if let Some(build) = world.pending_builds.get(&position) {
        return Some(build.value().clone());
    }
    world.pending_builds.iter().find_map(|build| {
        build
            .occupied
            .contains(&position)
            .then(|| build.value().clone())
    })
}

/// Finalize a reverse build at zero progress. Only the ConstructBlock
/// belongs to this operation, never a previous building at the same origin.
fn abort_pending_construct(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    by: BuilderRef,
    pending: PendingBuild,
) -> std::io::Result<()> {
    if world.pending_builds.remove(&pending.position).is_none() {
        return Ok(());
    }
    remove_team_plan(
        world,
        pending.team,
        (pending.position >> 16) as i16,
        pending.position as i16,
    );
    world.persistence_dirty.store(true, Ordering::Relaxed);
    let site = world
        .tiles
        .get(&pending.position)
        .filter(|t| is_construct_block(t.block))
        .map(|t| (t.team, t.block));
    if let Some((team, block)) = site {
        build_end(world, by, team, block, true);
    }
    remove_construct_tile(world, pending.position, &pending.occupied);
    let payload = encode_deconstruct_finish(
        by,
        &PendingBreak {
            position: pending.position,
            block: pending.block,
            occupied: pending.occupied,
            dynamic: false,
            team: pending.team,
            builder: pending.builder.clone(),
            last_seen: pending.last_seen,
            remaining_ticks: 0.0,
        },
    )?;
    out.broadcast_critical(frame_generated_packet(
        DECONSTRUCT_FINISH_PACKET_ID,
        &payload,
        false,
    )?);
    Ok(())
}

fn abort_dropped_player_plans(
    world: &DynamicWorld,
    player: &SessionPlayer,
    current: &HashSet<(bool, i32, i16)>,
    out: &dyn crate::network::outbound::FrameEmit,
) -> std::io::Result<()> {
    let dropped_builds: Vec<i32> = world
        .pending_builds
        .iter()
        .filter(|build| {
            build.builder.id == player.id
                && !current.contains(&(false, build.position, build.block))
                && !another_worker_has_place(world, player.id, build.position, build.block)
        })
        .map(|build| build.position)
        .collect();
    for position in dropped_builds {
        let Some((_, dropped)) = world.pending_builds.remove(&position) else {
            continue;
        };
        if pending_construct_progress(world, &dropped) > 0.0 {
            world.pending_builds.insert(
                position,
                PendingBuild {
                    activity: BuildActivity::Idle,
                    ..dropped
                },
            );
            continue;
        }
        remove_construct_tile(world, position, &dropped.occupied);
        remove_team_plan(
            world,
            player_team(world, player),
            (position >> 16) as i16,
            position as i16,
        );
        let mut payload = Vec::new();
        crate::network::codec::Writes::write_i(&mut payload, position)?;
        out.broadcast_critical(frame_generated_packet(
            REMOVE_TILE_PACKET_ID,
            &payload,
            false,
        )?);
    }

    let dropped_breaks: Vec<i32> = world
        .pending_breaks
        .iter()
        .filter(|pending| {
            pending.builder.id == player.id
                && !snapshot_covers_break(current, pending.position, &pending.occupied)
                && !another_worker_has_break(world, player.id, pending.position, &pending.occupied)
        })
        .map(|pending| pending.position)
        .collect();
    for position in dropped_breaks {
        // A materialized site keeps its partial work when this worker leaves.
        world.pending_breaks.remove(&position);
    }
    Ok(())
}

/// Official `InputHandler.unitControl` server gate (158.1): the unit must be
/// a standard unit (type 2), `state.rules.possessionAllowed` must hold,
/// Consumes `block`'s build cost from the TEAM's core inventory (official
pub(crate) fn consume_requirements(state: &GameState, team: u8, block: i16) -> bool {
    // A7: the live `WaveRules` carries the per-team TeamRule; the global-only
    // path below is used by the AI-construction caller (simulation.rs, team 1)
    // which has no rules handle. Network build plans go through
    // `consume_requirements_for` with the full official gate.
    consume_requirements_impl(state, None, team, block)
}

/// A7: official `ConstructBlock.checkRequired` gate — `team.rules().
/// infiniteResources || state.rules.infiniteResources` (JAR offsets 0-33).
pub(crate) fn consume_requirements_for(
    state: &GameState,
    rules: &crate::network::units::WaveRules,
    team: u8,
    block: i16,
) -> bool {
    consume_requirements_impl(state, Some(rules), team, block)
}

pub(crate) fn consume_requirements_impl(
    state: &GameState,
    rules: Option<&crate::network::units::WaveRules>,
    team: u8,
    block: i16,
) -> bool {
    // Official ConstructBlock: infiniteResources builds without requiring or
    // consuming core items (`progress >= 1f || state.rules.infiniteResources`).
    if state.infinite_resources.load(Ordering::Relaxed)
        || rules.is_some_and(|rules| {
            rules.infinite_resources || rules.team_rule(team).infinite_resources
        })
    {
        return true;
    }
    let requirements = crate::game::content::block_requirements(block);
    let cost_multiplier = rules
        .map(|rules| rules.build_cost_multiplier.max(0.0))
        .unwrap_or(1.0);
    let scaled: Vec<(usize, i32)> = requirements
        .iter()
        .map(|(item, amount)| {
            (
                *item,
                (*amount as f32 * cost_multiplier).round().max(0.0) as i32,
            )
        })
        .collect();
    let mut items = owner_items_mut(state, team);
    if scaled
        .iter()
        .any(|(item, amount)| items.get(*item).is_none_or(|stored| stored < amount))
    {
        return false;
    }
    for (item, amount) in scaled {
        items[item] -= amount;
    }
    true
}

/// Refunds half of `block`'s build cost into the TEAM's core inventory
/// (official deconstruction refunds the player's team).
pub(crate) fn refund_requirements(state: &GameState, team: u8, block: i16) {
    refund_requirements_impl(state, None, team, block);
}

pub(crate) fn refund_requirements_for(world: &DynamicWorld, team: u8, block: i16) {
    let rules = world.wave_rules.read();
    if world.game_state.infinite_resources.load(Ordering::Relaxed)
        || rules.infinite_resources
        || rules.team_rule(team).infinite_resources
    {
        return;
    }
    let refund_multiplier =
        rules.deconstruct_refund_multiplier.max(0.0) * rules.build_cost_multiplier.max(0.0);
    drop(rules);
    for (item, amount) in crate::game::content::block_requirements(block) {
        if !crate::network::simulation::campaign::refund(world, *item) {
            continue;
        }
        crate::network::core_inventory::deposit_core_items(
            world,
            team,
            *item as i16,
            (*amount as f32 * refund_multiplier).round().max(0.0) as i32,
        );
    }
}

pub(crate) fn refund_requirements_impl(
    state: &GameState,
    rules: Option<&crate::network::units::WaveRules>,
    team: u8,
    block: i16,
) {
    // The same infiniteResources gate that makes deconstruction free must
    // suppress its refund; otherwise a TeamRule/global infinite game mints
    // half the build cost on every break outside the Sandbox enum variant.
    if state.infinite_resources.load(Ordering::Relaxed)
        || rules
            .map(|rules| rules.infinite_resources || rules.team_rule(team).infinite_resources)
            .unwrap_or(false)
    {
        return;
    }
    let mut items = owner_items_mut(state, team);
    for (item, amount) in crate::game::content::block_requirements(block) {
        if let Some(stored) = items.get_mut(*item) {
            let refund_multiplier = rules
                .map(|rules| {
                    rules.deconstruct_refund_multiplier.max(0.0)
                        * rules.build_cost_multiplier.max(0.0)
                })
                .unwrap_or(0.5);
            *stored =
                stored.saturating_add((*amount as f32 * refund_multiplier).round().max(0.0) as i32);
        }
    }
}

pub(crate) fn base_block(world: &DynamicWorld, position: i32) -> i16 {
    let x = (position >> 16) as i16 as i32;
    let y = position as i16 as i32;
    if x < 0 || y < 0 || x >= world.width || y >= world.height {
        return 0;
    }
    world.base_blocks[(y * world.width + x) as usize]
}

pub(crate) fn base_origin(world: &DynamicWorld, position: i32) -> i32 {
    let block = base_block(world, position);
    let x = (position >> 16) as i16 as i32;
    let y = position as i16 as i32;
    let index = (y * world.width + x) as usize;
    if world.base_centers.get(index).copied().unwrap_or(true) {
        return position;
    }
    let size = i32::from(crate::game::content::block_size(block));
    for cy in y - size..=y + size {
        for cx in x - size..=x + size {
            if cx < 0 || cy < 0 || cx >= world.width || cy >= world.height {
                continue;
            }
            let candidate = (cx << 16) | (cy as u16 as i32);
            let candidate_index = (cy * world.width + cx) as usize;
            if world.base_centers[candidate_index]
                && base_block(world, candidate) == block
                && block_footprint(world, candidate, block)
                    .is_some_and(|positions| positions.contains(&position))
            {
                return candidate;
            }
        }
    }
    position
}

pub(crate) fn block_footprint(world: &DynamicWorld, origin: i32, block: i16) -> Option<Vec<i32>> {
    block_footprint_in(world.width, world.height, origin, block)
}

pub(crate) fn block_footprint_in(
    width: i32,
    height: i32,
    origin: i32,
    block: i16,
) -> Option<Vec<i32>> {
    let x = (origin >> 16) as i16 as i32;
    let y = origin as i16 as i32;
    let size = i32::from(crate::game::content::block_size(block));
    let offset = -(size - 1) / 2;
    let mut positions = Vec::with_capacity((size * size) as usize);
    for dy in 0..size {
        for dx in 0..size {
            let px = x + offset + dx;
            let py = y + offset + dy;
            if px < 0 || py < 0 || px >= width || py >= height {
                return None;
            }
            positions.push((px << 16) | (py as u16 as i32));
        }
    }
    Some(positions)
}

/// Publish map geometry after decoding the starting buildings and applying
/// any checkpoint. The live registry may then lose or replace map origins.
pub(crate) fn index_world(world: &mut DynamicWorld) {
    world.strategy.base_origins = Some(crate::network::combat::enemy::base_origins(
        &world.base_building_templates,
    ));
    index_footprints(world);
}

pub(crate) fn rebuild_footprints(world: &DynamicWorld) {
    index_footprints(world);
    initialize_proximity(world);
}

/// Publish a complete origin index before simulating any building. Keep
/// deletions separate since they hide the original map but do not occupy
/// a placement site. A checkpoint load can temporarily leave the index
/// incomplete while the new tiles are installed.
pub(crate) fn index_footprints(world: &DynamicWorld) {
    *world.strategy.indexed_deletions.write() = None;
    world.tile_footprint.clear();
    let mut removed = std::collections::HashMap::new();
    for tile in world.tiles.iter() {
        if tile.block == 0 {
            for &cell in &tile.occupied {
                if cell != tile.position {
                    removed.insert(cell, tile.position);
                }
            }
        } else {
            for &cell in &tile.occupied {
                world.tile_footprint.insert(cell, tile.position);
            }
        }
    }
    *world.strategy.indexed_deletions.write() = Some(removed);
}

/// MSAV and older checkpoints have no ordered proximity. Wait until the
/// complete footprint index and the effective unloader rules are available.
/// Preserve the saved order and exclusions when restoring a modern checkpoint.
pub(crate) fn initialize_proximity(world: &DynamicWorld) {
    crate::network::combat::initialize_targets(world);
    let routers: Vec<_> = world
        .tiles
        .iter()
        .filter(|tile| {
            super::router::Router::uninitialized(tile) || world.strategy.heat.lock().missing(tile)
        })
        .map(|tile| tile.value().clone())
        .collect();
    for tile in routers {
        super::router::proximity::initialize(world, &tile, None);
    }
}

pub(super) fn index_deletion(world: &DynamicWorld, origin: i32, cells: &[i32]) {
    if cells.len() <= 1 {
        return;
    }
    if let Some(removed) = world.strategy.indexed_deletions.write().as_mut() {
        for &cell in cells {
            if cell != origin {
                removed.insert(cell, origin);
            }
        }
    }
}

/// Match SaveIO's two layers whenever a dense grid is rebuilt. An empty
/// override may overlap an active building on the original footprint.
/// The visitor may only inspect this tile, never re-enter the tile map.
pub(crate) fn visit_map_cells(world: &DynamicWorld, mut visit: impl FnMut(i32, &DynamicTile)) {
    for empty in [true, false] {
        for tile in world.tiles.iter().filter(|t| (t.block == 0) == empty) {
            visit(tile.position, &tile);
            for &p in &tile.occupied {
                if p != tile.position {
                    visit(p, &tile);
                }
            }
        }
    }
}

pub(crate) fn dynamic_at(world: &DynamicWorld, position: i32) -> Option<DynamicTile> {
    project_at(world, position, DynamicTile::clone)
}

/// Collision tests only need block identity and solidity. Do not allocate copies of
/// inventories, payloads or logic state for each cell in a hitbox.
pub(crate) fn collision_block(world: &DynamicWorld, position: i32) -> Option<(i16, bool)> {
    project_at(world, position, |t| (t.block, t.check_solid()))
}

/// Read a projection of the live building at a cell or footprint proxy.
/// The callback runs under a tile guard and must only inspect its argument
/// and copied values. Look up other cells after this function returns.
pub(crate) fn project_at<T>(
    world: &DynamicWorld,
    position: i32,
    project: impl Fn(&DynamicTile) -> T,
) -> Option<T> {
    if let Some(tile) = world.tiles.get(&position) {
        return Some(project(tile.value()));
    }
    let origin = world.tile_footprint.get(&position).map(|p| *p);
    if let Some(origin) = origin {
        if let Some(tile) = world.tiles.get(&origin).filter(|t| t.block != 0) {
            return Some(project(tile.value()));
        }
    }
    // After publication an absent cell is a genuine miss. Resolve a
    // removed proxy only if its tombstone still covers the queried cell.
    let indexed = world
        .strategy
        .indexed_deletions
        .read()
        .as_ref()
        .map(|m| m.get(&position).copied());
    if let Some(deleted) = indexed {
        return world
            .tiles
            .get(&deleted?)
            .filter(|t| t.block == 0 && t.occupied.contains(&position))
            .map(|t| project(t.value()));
    }
    world.tiles.iter().find_map(|tile| {
        (tile.position == position || tile.occupied.contains(&position))
            .then(|| project(tile.value()))
    })
}

pub(crate) fn effective_building_team(world: &DynamicWorld, position: i32) -> u8 {
    if let Some(build) = world.pending_builds.get(&position) {
        return build.team;
    }
    if !world.pending_builds.is_empty() {
        if let Some(build) = world
            .pending_builds
            .iter()
            .find(|build| build.occupied.contains(&position))
        {
            return build.team;
        }
    }
    dynamic_at(world, position)
        .map(|tile| tile.team)
        .or_else(|| {
            let origin = base_origin(world, position);
            world
                .base_buildings
                .get(&origin)
                .map(|building| building.team)
                .or_else(|| {
                    matches!(base_block(world, origin), 339..=344)
                        .then(|| core_team_at_position(world, origin))
                        .flatten()
                })
        })
        .unwrap_or(0)
}

/// Official `team.data().getBuildings(block).size` equivalent: live buildings
/// of `block` owned by `team`, counting dynamic origins plus surviving
/// prebuilt/base buildings without double-counting replacements.
pub(crate) fn live_team_building_count(world: &DynamicWorld, team: u8, block: i16) -> usize {
    let mut count = world
        .tiles
        .iter()
        .filter(|tile| tile.block == block && tile.team == team)
        .count();
    for building in world.base_buildings.iter() {
        if building.block != block || building.team != team {
            continue;
        }
        let origin = building.position;
        if !world
            .tiles
            .get(&origin)
            .is_some_and(|tile| tile.block == block && tile.team == team)
        {
            count += 1;
        }
    }
    count
}

pub(crate) fn building_world_center(position: i32, block: i16) -> (f32, f32) {
    let tx = (position >> 16) as i16 as f32;
    let ty = position as i16 as f32;
    let size = f32::from(crate::game::content::block_size(block));
    let extra = ((size as i32 + 1) % 2) as f32 * 4.0;
    (tx * 8.0 + extra, ty * 8.0 + extra)
}

/// Official `Build.validPlace` core-protection + `placeRangeCheck` (Build.java).
pub(crate) fn placement_blocked_by_cores(
    world: &DynamicWorld,
    position: i32,
    block: i16,
    team: u8,
) -> bool {
    let rules = world.wave_rules.read();
    if rules.editor {
        return false;
    }
    let (px, py) = building_world_center(position, block);
    if rules.polygon_core_protection {
        let mut closest: Option<(u8, f32)> = None;
        let mut owners = crate::network::world::registered_core_teams(world);
        world.strategy.core_order.sort(&mut owners);
        for other in owners {
            if !rules.team_rule(other).protect_cores {
                continue;
            }
            for core in crate::network::world::team_core_snapshot(world, other) {
                let (cx, cy) = building_world_center(core.position, core.block);
                let dx = cx - px;
                let dy = cy - py;
                let dist2 = dx * dx + dy * dy;
                if closest.is_none_or(|(_, best)| dist2 < best) {
                    closest = Some((other, dist2));
                }
            }
        }
        if closest.is_some_and(|(owner, _)| owner != team) {
            return true;
        }
    } else {
        for other in crate::network::world::registered_core_teams(world) {
            if other == team {
                continue;
            }
            let radius = rules.enemy_core_radius_for(other);
            if !rules.team_rule(other).protect_cores {
                continue;
            }
            for core in crate::network::world::team_core_snapshot(world, other) {
                let (cx, cy) = building_world_center(core.position, core.block);
                if crate::game::within(cx, cy, px, py, radius + 8.) {
                    return true;
                }
            }
        }
    }
    if rules.place_range_check {
        let spec = crate::game::content::block_placement(block);
        let x = (position >> 16) as f32 * 8. + f32::from(spec.size);
        let y = f32::from(position as i16) * 8. + f32::from(spec.size);
        let conflicts = |owner: u8, pos: i32, kind: i16| {
            if owner == team
                || (owner == 0 && !rules.core_capture)
                || kind <= 0
                || !rules.team_rule(owner).check_placement
                || !crate::game::content::block_stats(kind).targetable
            {
                return false;
            }
            let (cx, cy) = building_world_center(pos, kind);
            let half = f32::from(crate::game::content::block_size(kind)) * 4.;
            let dx = cx - x;
            let dy = cy - y;
            (dx * dx + dy * dy).sqrt() - half < spec.overlap + 4.
        };
        if world
            .tiles
            .iter()
            .any(|t| conflicts(t.team, t.position, t.block))
            || world
                .base_buildings
                .iter()
                .any(|t| conflicts(t.team, t.position, t.block))
        {
            return true;
        }
    }
    false
}

pub(crate) fn effective_block(world: &DynamicWorld, position: i32) -> i16 {
    // Round 74 fix: O(1) exact-position lookup first. The previous linear
    // scan over every pending build ran once per tile checked by the mining
    // search, compounding with the number of active builds.
    if let Some(build) = world.pending_builds.get(&position) {
        return build.block;
    }
    // Multi-tile build footprints: a pending build covers `position` even
    // when it is not the origin tile.
    if !world.pending_builds.is_empty() {
        if let Some(build) = world
            .pending_builds
            .iter()
            .find(|build| build.occupied.contains(&position))
        {
            return build.block;
        }
    }
    dynamic_at(world, position)
        .map(|tile| tile.block)
        .unwrap_or_else(|| base_block(world, position))
}

/// Registers a construction plan whose work is advanced by the world loop
/// (SOL-003). Official BuilderComp.update: progress scales with
/// `state.rules.buildSpeed(team)` and the unit currently doing the work.
/// The build only advances while the placing player is active
/// (`last_seen` refreshed by their updates) or builder units assist.
pub(crate) fn schedule_build(world: &DynamicWorld, pending: &PendingBuild) {
    let remaining = if construction_is_instant(world) {
        0.0
    } else {
        let default = world.wave_rules.read().build_cost_multiplier;
        construction_ticks(
            pending.block,
            site_multiplier(world, pending.position, pending.block, default),
        )
    };
    if let Some(mut build) = world.pending_builds.get_mut(&pending.position) {
        build.remaining_ticks = remaining;
    }
}

/// `ConstructBuild.progress` for a RequestBlockSnapshot. Vanilla
/// `BuilderComp` drops the plan when `cb.current != plan.block`; the
/// snapshot must therefore carry the target id and a 0..=1 progress.
pub(crate) fn pending_construct_progress(world: &DynamicWorld, pending: &PendingBuild) -> f32 {
    world
        .tiles
        .get(&pending.position)
        .filter(|tile| {
            is_construct_block(tile.block) && tile.stored_amount == i32::from(pending.block)
        })
        .map_or_else(
            || construct_progress_from_remaining(world, pending.block, pending.remaining_ticks),
            |tile| tile.production_progress,
        )
}

fn construct_progress_from_remaining(
    world: &DynamicWorld,
    block: i16,
    remaining_ticks: f32,
) -> f32 {
    let total = construction_ticks(block, world.wave_rules.read().build_cost_multiplier);
    (1.0 - remaining_ticks / total).clamp(0.0, 1.0)
}

/// The rule also prices each item as it is consumed. Only the time
/// denominator belongs to the site. Unmaterialized queues have no
/// saved ConstructBuild and use the rule in effect at their first step.
fn site_multiplier(world: &DynamicWorld, position: i32, block: i16, fallback: f32) -> f32 {
    world
        .tiles
        .get(&position)
        .filter(|t| is_construct_block(t.block) && t.stored_amount == i32::from(block))
        .and_then(|t| t.modifiers.site_cost_multiplier)
        .unwrap_or(fallback)
}

/// Remaining work is measured in Alpha ticks. Team speed scales the
/// work performed per tick and must not also scale the initial cost.
pub(crate) fn construction_ticks(block: i16, cost_multiplier: f32) -> f32 {
    const ALPHA_BUILD_SPEED: f32 = 0.5;
    (crate::game::content::block_build_time(block) * cost_multiplier.max(0.0) / ALPHA_BUILD_SPEED)
        .max(1.0)
}

/// Deconstruct progress starts at 1 and falls as `remaining_ticks` drops.
pub(crate) fn pending_break_progress(world: &DynamicWorld, pending: &PendingBreak) -> f32 {
    let total = construction_ticks(pending.block, world.wave_rules.read().build_cost_multiplier);
    world
        .tiles
        .get(&pending.position)
        .filter(|t| is_construct_block(t.block) && t.stored_amount == i32::from(pending.block))
        .map_or_else(
            || (pending.remaining_ticks / total).clamp(0.0, 1.0),
            |t| t.production_progress,
        )
}

/// Step isolated queues and their sites together in component tests.
/// The live scheduler invokes the same per-body path from its group.
#[cfg(test)]
pub(crate) fn simulate_constructions(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) -> bool {
    let mut changed = false;
    if !world.strategy.player_plans.is_empty() {
        changed |= queue::advance(world, out, delta_ticks);
    }
    changed |= advance_sites(world, out, delta_ticks);
    changed
}

/// Detached builders from older checkpoints and accumulated assistance.
/// Live player queues have already spent their credit in the unit group.
/// A possessed build tower works later, in its own building turn.
pub(crate) fn advance_sites(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) -> bool {
    if world.pending_builds.is_empty() {
        return false;
    }
    let rules = world.wave_rules.read().clone();
    let mut changed = false;
    let keys: Vec<i32> = world
        .pending_builds
        .iter()
        .map(|build| *build.key())
        .collect();

    for key in keys {
        let Some(mut pending) = world.pending_builds.get(&key).map(|entry| entry.clone()) else {
            continue;
        };
        if pending.activity == BuildActivity::Idle {
            continue;
        }
        let reverse = pending.activity == BuildActivity::Deconstruct;
        let instant = construction_is_instant(world);
        let speed = delta_ticks.max(0.0) * rules.build_speed_for(pending.team).max(0.0);
        let managed = world
            .strategy
            .player_plans
            .contains_key(&pending.builder.unit_id);
        let contribution = if managed {
            0.
        } else {
            player_plan_work(
                world,
                &pending.builder,
                key,
                pending.last_seen,
                instant,
                speed,
            )
        };
        let mut help = 0.;
        if !reverse {
            help += world
                .enemies
                .iter()
                .filter(|unit| {
                    unit.team == pending.team
                        && pending.builder.controlled_unit.standard_id() != Some(unit.id)
                        // Active controllers have already worked during
                        // their physical turn, before choosing another plan.
                        && !matches!(unit.authority, UnitAuthority::Player { .. } | UnitAuthority::Logic { .. })
                        && unit.update_building
                        && !world.game_state.extras.builders.contains_key(&unit.id)
                        && unit_has_place_plan(unit, key)
                        && unit_within_build_range(unit, key)
                })
                .map(|unit| unit_construction_work(&unit, delta_ticks))
                .sum::<f32>()
                * rules.build_speed_for(pending.team);
            help += (pending.assist_progress - pending.applied_assist).max(0.0);
        }
        pending.applied_assist = pending.assist_progress;
        if !managed || help > 0. {
            changed |= advance_site(
                world,
                out,
                pending,
                &rules,
                work::Turn::scheduled(contribution),
                help,
            );
        }
    }
    changed
}

/// All contributors use the same fractional progress, payment and finish
/// path. A builder acts once for its own turn. Helpers supply only the
/// work that their controllers left on this site.
fn advance_site(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    mut pending: PendingBuild,
    rules: &WaveRules,
    turn: work::Turn,
    help: f32,
) -> bool {
    let key = pending.position;
    let mut changed = false;
    let reverse = pending.activity == BuildActivity::Deconstruct;
    let instant = construction_is_instant(world);
    let pilot = matches!(turn, work::Turn::Player(_));
    let (by, body, contribution) = turn.resolve(world, &pending.builder, pending.team, rules);
    let multiplier = site_multiplier(world, key, pending.block, rules.build_cost_multiplier);
    let total = construction_ticks(pending.block, multiplier);
    let before = pending.remaining_ticks;
    let work = body.map_or(0., |u| u.rate() * contribution) + help;
    let progress = if instant {
        pending.remaining_ticks = if reverse { total } else { 0.0 };
        if reverse {
            0.
        } else {
            1.
        }
    } else {
        let cost = crate::game::content::block_build_time(pending.block) * multiplier;
        let increment = if contribution > 0. {
            body.map_or(0., |u| u.increment(cost, contribution))
        } else {
            0.
        } + help / total;
        if let Some(value) =
            resources::advance(world, &pending, rules, increment, pilot.then_some(by))
        {
            pending.remaining_ticks = total * (1. - value);
            value
        } else {
            // Compatibility for pre-materialized scheduler rows.
            pending.remaining_ticks = if reverse {
                (before + work).min(total)
            } else {
                (before - work).max(0.)
            };
            (1. - pending.remaining_ticks / total).clamp(0., 1.)
        }
    };
    let ready = if reverse {
        progress <= 0.0
    } else {
        pending.remaining_ticks <= 0.0
    };
    if before != pending.remaining_ticks {
        if let Some(mut build) = world.pending_builds.get_mut(&key) {
            build.remaining_ticks = pending.remaining_ticks;
            build.applied_assist = pending.applied_assist;
        }
        sync_construct_tile_progress(world, key, pending.block, progress);
        changed = true;
    }
    if ready {
        let by = if pilot {
            by
        } else {
            work::credited(world, key, by)
        };
        let result = if reverse {
            abort_pending_construct(world, out, by, pending)
        } else {
            finish_pending_build_as(world, out, pending, by)
        };
        if let Err(err) = result {
            warn!("Could not finish construction at {}: {}", key, err);
        }
        changed = true;
    }
    changed
}

/// A legacy pending operation may predate the client queue or come from
/// a stand-alone world. Live queues account for their own individual turns.
fn player_plan_work(
    world: &DynamicWorld,
    builder: &SessionPlayer,
    position: i32,
    last_seen: Instant,
    infinite_now: bool,
    speed: f32,
) -> f32 {
    const ALPHA_BUILD_RANGE: f32 = 220.0;
    if infinite_now {
        return speed;
    }
    let now = Instant::now();
    let active = now.saturating_duration_since(last_seen) <= std::time::Duration::from_secs(5);
    if active {
        return speed;
    }
    let presence = world
        .player_sessions
        .get(&builder.unit_id)
        .map(|session| (session.x, session.y, session.building))
        .or_else(|| {
            world.player_sessions.iter().find_map(|session| {
                (session.id == builder.id).then_some((session.x, session.y, session.building))
            })
        });
    let Some((x, y, building)) = presence else {
        return 0.0;
    };
    if !building {
        return 0.0;
    }
    let (bx, by) = unit_plan_world(position);
    if (x - bx).hypot(y - by) <= ALPHA_BUILD_RANGE {
        speed
    } else {
        0.0
    }
}

/// A successful ConstructFinish runs the visible placement effect
/// before the build objective and campaign counters. Core upgrades and
/// repairs have their own events and do not reach this effect.
pub(crate) fn placed_block(
    world: &DynamicWorld,
    builder: BuilderRef,
    team: u8,
    position: i32,
    block: i16,
) {
    if !crate::network::fog::applies(&world.wave_rules.read(), team)
        || world.strategy.fog.read().visible(
            team,
            (position >> 16) as f32 * 8.,
            position as i16 as f32 * 8.,
        )
    {
        world
            .game_state
            .extras
            .destruction
            .lock()
            .placement_pitch(Instant::now());
    }
    build_end(world, builder, team, block, false);
}

pub(crate) fn finish_pending_build(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    pending: PendingBuild,
) -> std::io::Result<()> {
    let by = session_builder_ref(&pending.builder);
    finish_pending_build_as(world, out, pending, by)
}

fn finish_pending_build_as(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    pending: PendingBuild,
    by: BuilderRef,
) -> std::io::Result<()> {
    // No persistence_lock here: every caller (the world loop, apply_build_plans)
    // already holds it, and parking_lot mutexes are not reentrant — taking it
    // again deadlocked the loop the first time a plan completed (SOL-003).
    if world.pending_builds.remove(&pending.position).is_none() {
        return Ok(());
    }
    let mut finished_count = live_team_building_count(world, pending.team, pending.block);
    let replacing_same = pending.occupied.iter().any(|&pos| {
        world
            .tiles
            .get(&pos)
            .is_some_and(|t| t.block == pending.block && t.team == pending.team)
    }) || pending.occupied.iter().any(|&pos| {
        let origin = base_origin(world, pos);
        world
            .base_buildings
            .get(&origin)
            .is_some_and(|b| b.block == pending.block && b.team == pending.team)
    });
    if replacing_same && finished_count > 0 {
        finished_count -= 1;
    }
    if world
        .wave_rules
        .read()
        .is_over_placement_limit(pending.block, finished_count, pending.team)
    {
        world.pending_builds.insert(pending.position, pending);
        return Ok(());
    }
    let replaceable = replacement::fits(
        world,
        pending.team,
        pending.position,
        pending.block,
        pending.rotation,
        &pending.occupied,
    );
    if !replaceable || !resources::settle(world, &pending, &world.wave_rules.read()) {
        // Official ConstructBuild stays on the tile when checkRequired
        // fails (`canFinish = false`); REMOVE_TILE here destroyed the
        // client's ConstructBlock and left the beam on a ghost.
        world.pending_builds.insert(pending.position, pending);
        return Ok(());
    }
    let generation = crate::network::world::assign_new_building_generation(world, pending.position);
    replacement::clear_covered(world, &pending.occupied);
    world.tiles.insert(
        pending.position,
        DynamicTile {
            logic_control: None,
            payload_inventory: Vec::new(),
            position: pending.position,
            block: pending.block,
            rotation: pending.rotation,
            team: pending.team,
            config: pending.config.clone(),
            enabled: true,
            message: None,
            occupied: pending.occupied,
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
            power_stored: 0.0,
            power_links: Vec::new(),
            liquid_inventory: Vec::new(),
            stored_liquid: -1,
            liquid_amount: 0.0,
            output_liquid_amount: 0.0,
            junction_items: Vec::new(),
            mass_driver_incoming: Vec::new(),
            mass_driver_rotation: 90.0,
            mass_driver_waiting: Vec::new(),
            payload: None,
            payload_progress: 0.0,
            payload_rotation: 0.0,
            payload_accum: Vec::new(),
            health: crate::game::content::block_health(pending.block),
            door_open: false,
            shield: crate::game::content::block_stats(pending.block).shield_health,
            light_color: crate::network::world::default_light_color(),
            modifiers: Default::default(),
            building_data: None,
            memory: Vec::new(),
            duct_rec_dir: 0,
            unloader_offset: 0,
            conveyor_items: Vec::new(),
            turret: None,
            factory_command: None,
            stack_state: 0,
            stack_link: -1,
            stack_cooldown: 0.0,
            generation,
        },
    );
    let placement_changes =
        building_placement::after_placement(world, pending.position, &pending.config);
    let final_config = world
        .tiles
        .get(&pending.position)
        .map(|tile| tile.config.clone())
        .unwrap_or_else(|| pending.config.clone());
    invalidate_navigation_for_block(world, pending.block);
    super::plans::placed(world, pending.team, pending.position, pending.block);
    // Round 74e: the world loop persists dirty state every <=1 s
    // through the async PersistenceWorker — a synchronous
    // serde+fsync save here ran INSIDE the tick under
    // persistence_lock and stalled the world (tick_max up to
    // ~99 ms on the user's machine during builds).
    world.persistence_dirty.store(true, Ordering::Relaxed);
    let plan = BuildPlan {
        breaking: false,
        position: pending.position,
        block: pending.block,
        rotation: pending.rotation,
        config: final_config,
    };
    let payload = encode_construct_finish(by, &plan, pending.rotation, pending.team)?;
    placed_block(world, by, pending.team, pending.position, pending.block);
    cores::register(world, pending.team, pending.position, pending.block);
    out.broadcast_critical(frame_generated_packet(
        CONSTRUCT_FINISH_PACKET_ID,
        &payload,
        false,
    )?);
    broadcast_placement_power_configs(out, pending.builder.id, &placement_changes)?;
    Ok(())
}

pub(crate) fn schedule_break(world: &DynamicWorld, pending: &PendingBreak) {
    let remaining = if construction_is_instant(world) {
        0.0
    } else {
        let default = world.wave_rules.read().build_cost_multiplier;
        construction_ticks(
            pending.block,
            site_multiplier(world, pending.position, pending.block, default),
        )
    };
    if let Some(mut operation) = world.pending_breaks.get_mut(&pending.position) {
        operation.remaining_ticks = remaining;
    }
}

/// Advances every registered deconstruction by `delta` while the acting
/// player is active, completing through `finish_pending_break`.
pub(crate) fn simulate_breaks(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) -> bool {
    let keys: Vec<i32> = world
        .pending_breaks
        .iter()
        .map(|operation| *operation.key())
        .collect();
    let mut changed = false;
    let rules = world.wave_rules.read().clone();
    for key in keys {
        let Some(operation) = world.pending_breaks.get(&key).map(|entry| entry.clone()) else {
            continue;
        };
        if world
            .strategy
            .player_plans
            .contains_key(&operation.builder.unit_id)
        {
            continue;
        }
        let speed = delta_ticks.max(0.) * rules.build_speed_for(operation.team).max(0.);
        let work = player_plan_work(
            world,
            &operation.builder,
            key,
            operation.last_seen,
            construction_is_instant(world),
            speed,
        );
        changed |= advance_break(world, out, operation, &rules, work::Turn::scheduled(work));
    }
    changed
}

fn advance_break(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    operation: PendingBreak,
    rules: &WaveRules,
    turn: work::Turn,
) -> bool {
    let key = operation.position;
    let pilot = matches!(turn, work::Turn::Player(_));
    let (by, body, work) = turn.resolve(world, &operation.builder, operation.team, rules);
    if !construction_is_instant(world) {
        // An enabled builder starts the site even when a dynamic rate
        // gives this turn zero progress. No such turn occurs while idle.
        if !pilot && work <= 0. {
            return false;
        }
        let Some(builder) = body else {
            return false;
        };
        let multiplier = site_multiplier(world, key, operation.block, rules.build_cost_multiplier);
        let cost = crate::game::content::block_build_time(operation.block) * multiplier;
        let step = builder.increment(cost, work);
        let Some(progress) =
            dismantle::player_step(world, &operation, rules, step, pilot.then_some(by))
        else {
            world.pending_breaks.remove(&key);
            return false;
        };
        if let Some(mut pending) = world.pending_breaks.get_mut(&key) {
            pending.remaining_ticks = progress * construction_ticks(operation.block, multiplier);
        }
        if progress > 0. {
            return true;
        }
    }
    let by = if pilot {
        by
    } else {
        work::credited(world, key, by)
    };
    if let Err(err) = finish_pending_break_as(world, out, operation, by) {
        warn!("Could not finish pending deconstruction: {}", err);
    }
    true
}

pub(crate) fn finish_pending_break(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    pending: PendingBreak,
) -> std::io::Result<()> {
    let by = session_builder_ref(&pending.builder);
    finish_pending_break_as(world, out, pending, by)
}

fn finish_pending_break_as(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    pending: PendingBreak,
    by: BuilderRef,
) -> std::io::Result<()> {
    record_finish_entered();
    // No persistence_lock here (callers hold it; parking_lot is not
    // reentrant — see finish_pending_build).
    let site = dismantle::active(world, &pending);
    if world.pending_breaks.remove(&pending.position).is_none()
        || (!site && effective_block(world, pending.position) != pending.block)
    {
        return Ok(());
    }
    finish_removal(
        world,
        out,
        Removal {
            unit: by,
            team: pending.team,
            block: pending.block,
            position: pending.position,
            occupied: pending.occupied,
            dynamic: pending.dynamic || site,
            refund: !site && !crate::game::content::block_stats(pending.block).instant_deconstruct,
        },
    )
}

struct Removal {
    unit: BuilderRef,
    team: u8,
    block: i16,
    position: i32,
    occupied: Vec<i32>,
    dynamic: bool,
    refund: bool,
}

fn finish_removal(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    pending: Removal,
) -> std::io::Result<()> {
    // BeginBreak normally replaces the old building with a ConstructBlock
    // owned by the worker. Instant props skip that replacement entirely.
    let (team, block) = if crate::game::content::block_stats(pending.block).instant_deconstruct {
        (
            effective_building_team(world, pending.position),
            pending.block,
        )
    } else {
        (pending.team, construct_block_id(pending.block))
    };
    let removed_core = matches!(pending.block, 339..=344)
        .then(|| crate::network::world::core_team_at_position(world, pending.position));
    if pending.dynamic {
        building_placement::remove_building_from_world(world, pending.position);
    } else {
        building_placement::retire_base_building(world, base_origin(world, pending.position));
    }
    replacement::mark_vacant(world, &pending.occupied);
    if !pending.dynamic && base_block(world, pending.position) == 0 {
        index_deletion(world, pending.position, &pending.occupied);
        world.tiles.insert(
            pending.position,
            DynamicTile {
                position: pending.position,
                occupied: pending.occupied.clone(),
                health: f32::MAX,
                config: vec![0],
                ..Default::default()
            },
        );
    }
    if let Some(Some(team)) = removed_core {
        crate::network::core_inventory::storage::core_removed(world, team, pending.position);
        reregister_team_core(world, team);
    } else {
        crate::network::core_inventory::storage::storage_removed(
            world,
            pending.team,
            pending.block,
        );
    }
    if pending.refund {
        refund_requirements_for(world, pending.team, pending.block);
    }
    // The broken block's ghost plan disappears (official InputHandler break
    // iterates team plans and removes the matching position).
    remove_team_plan(
        world,
        pending.team,
        (pending.position >> 16) as i16,
        pending.position as i16,
    );
    // Round 74e: the world loop persists dirty state every <=1 s
    // through the async PersistenceWorker — a synchronous
    // serde+fsync save here ran INSIDE the tick under
    // persistence_lock and stalled the world (tick_max up to
    // ~99 ms on the user's machine during builds).
    world.persistence_dirty.store(true, Ordering::Relaxed);
    let payload = deconstruct_payload(pending.position, pending.block, pending.unit)?;
    build_end(world, pending.unit, team, block, true);
    out.broadcast_critical(frame_generated_packet(
        DECONSTRUCT_FINISH_PACKET_ID,
        &payload,
        false,
    )?);
    record_finish_enqueued();
    Ok(())
}

impl From<&SessionPlayer> for BuilderRef {
    fn from(player: &SessionPlayer) -> Self {
        session_builder_ref(player)
    }
}

pub(crate) fn session_builder_ref(player: &SessionPlayer) -> BuilderRef {
    match player.controlled_unit {
        ControlledUnit::Building(pos) => BuilderRef::Building(pos),
        ControlledUnit::Standard(id) => id.into(),
        ControlledUnit::Core => player.unit_id.into(),
    }
}

pub(crate) fn encode_begin_place(
    player: &SessionPlayer,
    pending: &PendingBuild,
) -> std::io::Result<Vec<u8>> {
    encode_begin_place_for_unit(
        session_builder_ref(player),
        pending.position,
        pending.block,
        pending.rotation,
        pending.team,
        &[0],
    )
}

pub(crate) fn encode_begin_place_for_unit(
    unit_id: impl Into<BuilderRef>,
    position: i32,
    block: i16,
    rotation: u8,
    team: u8,
    config: &[u8],
) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::Writes;
    let x = (position >> 16) as i16 as i32;
    let y = position as i16 as i32;
    let mut payload = Vec::new();
    write_builder_ref(&mut payload, unit_id)?;
    payload.write_s(block)?;
    payload.write_b(team)?;
    payload.write_i(x)?;
    payload.write_i(y)?;
    payload.write_i(i32::from(rotation as i8))?;
    payload.extend_from_slice(&outbound_typeio_object(config));
    Ok(payload)
}

pub(crate) fn encode_begin_break(
    unit: impl Into<BuilderRef>,
    team: u8,
    position: i32,
) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::Writes;
    let x = (position >> 16) as i16 as i32;
    let y = position as i16 as i32;
    let mut payload = Vec::new();
    write_builder_ref(&mut payload, unit)?;
    payload.write_b(team)?;
    payload.write_i(x)?;
    payload.write_i(y)?;
    Ok(payload)
}

pub(crate) fn encode_deconstruct_finish(
    by: BuilderRef,
    pending: &PendingBreak,
) -> std::io::Result<Vec<u8>> {
    deconstruct_payload(pending.position, pending.block, by)
}

fn deconstruct_payload(position: i32, block: i16, unit: BuilderRef) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::Writes;
    let mut payload = Vec::new();
    payload.write_i(position)?;
    payload.write_s(block)?;
    write_builder_ref(&mut payload, unit)?;
    Ok(payload)
}

/// Unit contact removes breakable scenery immediately. There is no build
/// plan, construction placeholder, inventory refund or player action.
pub(crate) fn break_prop(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    position: i32,
    actor: Option<(i32, u8)>,
) {
    let block = effective_block(world, position);
    if !crate::game::content::block_stats(block).unit_move_breakable {
        return;
    }
    crate::network::simulation::statistics::prop(
        world,
        effective_building_team(world, position),
        actor.map(|(_, team)| team),
        block,
    );
    let unit = actor.map_or(-1, |(id, _)| id);
    let occupied = vec![position];
    let generation = crate::network::world::assign_new_building_generation(world, position);
    world.tiles.insert(
        position,
        DynamicTile {
            position,
            generation,
            occupied,
            ..Default::default()
        },
    );
    world.tile_footprint.remove(&position);
    world.base_buildings.remove(&position);
    terrain::block_changed(world, &[position], 0);
    crate::network::combat::unit_combat::invalidate_navigation_for_block(world, block);
    world.persistence_dirty.store(true, Ordering::Relaxed);
    if let Ok(frame) = deconstruct_payload(position, block, unit.into())
        .and_then(|payload| frame_generated_packet(DECONSTRUCT_FINISH_PACKET_ID, &payload, false))
    {
        out.broadcast_critical(frame);
    }
}
