//! A player can outlive the unit or building it controlled. Keep the dead
//! profile for the connection, with no avatar, until a valid core spawns one.
use super::{switch_player_unit, StatusContainer};
use crate::game::{
    content::unit_movement,
    mounts::weapon_mounts,
    unit_types::{core_block_unit_type, core_unit_dock, unit_stats, unit_supports_env},
};
use crate::network::{
    buildings::{construction::building_world_center, plans::detach_player_plans},
    codec::Writes,
    outbound::FrameEmit,
    protocol::PLAYER_SPAWN_PACKET_ID,
    wire::{encode::frame_generated_packet, unit_control::best_team_core},
    world::{ControlledUnit, DynamicWorld, PlayerCombatState, SessionPlayer, TeamCore},
};
use crate::state::weapons::Armament;
use std::sync::atomic::Ordering;

pub(crate) mod joining;

pub(crate) const DELAY: f32 = 60.;

fn clear_input(p: &mut SessionPlayer) {
    p.boosting = false;
    p.shooting = false;
    p.weapon_aim = None;
    p.building = false;
    p.active_plans.clear();
    p.mining_position = None;
    p.mining_progress = 0.;
    p.carried_item = -1;
    p.carried_amount = 0;
    p.velocity_x = 0.;
    p.velocity_y = 0.;
    p.docked_type = None;
}

/// Player.update clears an invalid unit. This happens independently of
/// whether the player was in a normal unit or the internal unit of a block.
pub(crate) fn detach(world: &DynamicWorld, lost: ControlledUnit) {
    let stale: Vec<_> = world
        .player_sessions
        .iter()
        .filter(|p| p.controlled_unit == lost)
        .map(|p| (*p.key(), p.id))
        .collect();
    for (id, owner) in stale {
        let Some((x, y)) = world
            .player_sessions
            .get_mut(&id)
            .filter(|p| p.id == owner && p.controlled_unit == lost)
            .map(|mut p| {
                p.controlled_unit = ControlledUnit::Core;
                clear_input(&mut p);
                (p.x, p.y)
            })
        else {
            continue;
        };
        await_core(world, id, owner, (x, y), DELAY);
    }
}

/// TypeIO read a null unit. Player.clearUnit lets the abandoned core
/// body live until its own update, when it despawns without a kill.
pub(crate) fn release(world: &DynamicWorld, player: &mut SessionPlayer) {
    let old = crate::network::combat::avatar::body(world, player.unit_id);
    switch_player_unit(world, player, None);
    clear_input(player);
    world.player_sessions.insert(player.unit_id, player.clone());
    await_core(
        world,
        player.unit_id,
        player.id,
        (player.x, player.y),
        DELAY,
    );
    if let Some(mut unit) = old {
        unit.authority = super::default_unit_authority(world, &unit);
        let id = unit.id;
        world.register_body(&unit);
        world.enemies.insert(id, unit);
    }
}

/// Taking another body cancels a pending spawn, even on a team that
/// currently has no core. This profile stays out of the avatar group
/// while its session refers to the building or unit.
pub(crate) fn take_control(world: &DynamicWorld, player: &SessionPlayer) {
    // The saved profile records the core hull. Its live substitute has
    // independent health, often far above the profile format's limit.
    let team = crate::network::wire::auth::player_team(world, player);
    let kind = crate::network::combat::avatar::session_kind(world, player, team);
    let Some(profile) = world
        .players
        .get_mut(&player.unit_id)
        .filter(|p| p.player_id == player.id)
        .map(|mut p| {
            p.dead = false;
            p.health = unit_stats(kind).expect("core ship").health;
            p.respawn_timer = 0.;
            p.x = player.x;
            p.y = player.y;
            p.clone()
        })
    else {
        return;
    };
    world.player_profiles.insert(profile.uuid.clone(), profile);
    world.persistence_dirty.store(true, Ordering::Relaxed);
}

pub(crate) fn lose_avatar(world: &DynamicWorld, id: i32) {
    let Some((player_id, pos)) = world
        .player_sessions
        .get_mut(&id)
        .filter(|s| s.controlled_unit == ControlledUnit::Core)
        .map(|mut session| {
            clear_input(&mut session);
            (session.id, (session.x, session.y))
        })
    else {
        return;
    };
    await_core(world, id, player_id, pos, DELAY);
}

fn retire_avatar(state: &mut PlayerCombatState, delay: f32) {
    state.health = 0.;
    state.shield = 0.;
    state.dead = true;
    state.respawn_timer = delay;
    state.payloads.clear();
    state.flag = 0.;
    state.clear_statuses();
}

/// A new connection has no surviving ship of its own. A stored profile
/// cannot create one on a team that has lost its last viable spawn point.
pub(crate) fn join_without_core(state: &mut PlayerCombatState) {
    let delay = if state.dead {
        state.respawn_timer
    } else {
        DELAY
    };
    retire_avatar(state, delay);
}

/// A profile is tied to one world and team. A change of either must not
/// carry the retired ship's payload, statuses, position or death timer.
pub(crate) fn fresh_profile(
    world: &DynamicWorld,
    team: u8,
    player_id: i32,
    unit_id: i32,
    uuid: String,
) -> PlayerCombatState {
    let origin = crate::network::world::core_world_for_team(world, team);
    fresh_profile_at(world, team, player_id, unit_id, uuid, origin)
}

fn fresh_profile_at(
    world: &DynamicWorld,
    team: u8,
    player_id: i32,
    unit_id: i32,
    uuid: String,
    origin: (f32, f32),
) -> PlayerCombatState {
    let core = ready_core(world, team, origin.0, origin.1);
    let (x, y) = core
        .map(|c| building_world_center(c.position, c.block))
        .unwrap_or(origin);
    let mut profile = PlayerCombatState {
        core_kind: core.and_then(|c| core_block_unit_type(c.block)),
        flag: 0.,
        payloads: Vec::new(),
        uuid,
        player_id,
        unit_id,
        x,
        y,
        health: crate::network::combat::avatar::spawn_health(world, team, x, y),
        shield: 0.,
        status_effect: -1,
        status_duration: 0.,
        statuses: Vec::new(),
        dead: false,
        respawn_timer: 0.,
        team,
    };
    if core.is_none() {
        join_without_core(&mut profile);
    }
    profile
}

pub(crate) fn confirm_join(world: &DynamicWorld, player: &SessionPlayer) {
    let Some(state) = world.players.get(&player.unit_id).map(|s| s.clone()) else {
        return;
    };
    if state.player_id == player.id
        && !state.dead
        && player.controlled_unit == ControlledUnit::Core
        && ready_core(world, state.team, state.x, state.y).is_none()
    {
        await_core(
            world,
            state.unit_id,
            state.player_id,
            (state.x, state.y),
            DELAY,
        );
    } else if state.player_id == player.id && !state.dead {
        if player.controlled_unit == ControlledUnit::Core {
            world.register_core_ship(
                player.unit_id,
                crate::network::combat::avatar::core_ship_type(world, &state),
            );
        }
        super::interpolation::reset(world, player, std::time::Instant::now());
    }
}

fn await_core(world: &DynamicWorld, id: i32, owner: i32, (x, y): (f32, f32), delay: f32) {
    detach_player_plans(world, id, owner);
    crate::network::combat::mounts::release_pilot(world, id);
    let Some(profile) = world
        .players
        .get_mut(&id)
        .filter(|s| s.player_id == owner && !s.dead)
        .map(|mut state| {
            state.x = x;
            state.y = y;
            retire_avatar(&mut state, delay);
            state.clone()
        })
    else {
        return;
    };
    world.player_profiles.insert(profile.uuid.clone(), profile);
    world.persistence_dirty.store(true, Ordering::Relaxed);
}

fn spawn_kind(world: &DynamicWorld, core: TeamCore) -> Option<i16> {
    let kind = core_block_unit_type(core.block)?;
    unit_supports_env(kind, world.wave_rules.read().env).then_some(kind)
}

pub(crate) fn ready_core(world: &DynamicWorld, team: u8, x: f32, y: f32) -> Option<TeamCore> {
    best_team_core(world, team, x, y).filter(|&core| spawn_kind(world, core).is_some())
}

pub(crate) fn next_id(world: &DynamicWorld) -> i32 {
    const FIRST: i32 = 2_500_000;
    let counter = &world.next_player_unit_id;
    // Every socket can have an outstanding hull and the map may also
    // reserve some of this range. Do not spin if all slots are occupied.
    for _ in 0..=500_000 {
        let id = counter.fetch_add(1, Ordering::Relaxed);
        if !(FIRST..3_000_000).contains(&id) {
            // A long-running round can exhaust the player band. Stay
            // below the IDs reserved for newly produced world entities.
            let _ = counter.compare_exchange(
                id.wrapping_add(1),
                FIRST,
                Ordering::Relaxed,
                Ordering::Relaxed,
            );
            continue;
        }
        if !world.strategy.synced.occupied(id)
            && !world.players.contains_key(&id)
            && !world.enemies.contains_key(&id)
            && !world.player_sessions.contains_key(&id)
            && !world.strategy.joining.lock().contains_key(&id)
        {
            return id;
        }
    }
    world.next_entity_id()
}

/// Docking creates a new body at the controlled unit, without the core's
/// launch impulse, initial cooldown or PlayerSpawn packet.
#[derive(Clone, Copy)]
enum Origin {
    Core(TeamCore),
    Dock { x: f32, y: f32, rotation: f32 },
}

/// A ship leaving a core starts with an upward impulse and full reload
/// timers. A pilot leaving a dock uses the normal unit defaults instead.
fn launch(world: &DynamicWorld, id: i32, player: Option<&mut SessionPlayer>, kind: i16) {
    if let Some(p) = player {
        let size = unit_movement(kind).hit_size;
        p.velocity_y = 3. / (size * size * std::f32::consts::PI);
    }
    let mut guns = Armament::new(kind);
    for (mount, spec) in guns.mounts.iter_mut().zip(weapon_mounts(kind)) {
        mount.reload = spec.reload;
    }
    world.game_state.extras.weapons.insert(id, guns);
}

fn install(
    world: &DynamicWorld,
    mut player: Option<&mut SessionPlayer>,
    mut state: PlayerCombatState,
    origin: Origin,
    kind: i16,
) -> i32 {
    let previous = state.unit_id;
    let id = next_id(world);
    let (x, y, rotation) = match origin {
        Origin::Core(core) => {
            let (x, y) = building_world_center(core.position, core.block);
            (x, y, 90.)
        }
        Origin::Dock { x, y, rotation } => (x, y, rotation),
    };
    if let Some(p) = player.as_deref_mut() {
        switch_player_unit(world, p, None);
        let cursor = (p.shooting, p.boosting);
        clear_input(p);
        if state.dead {
            // A live cursor can precede the new body's first control packet.
            (p.shooting, p.boosting) = cursor;
            p.building = true;
        }
        p.unit_id = id;
        p.x = x;
        p.y = y;
        p.rotation = rotation;
    }
    detach_player_plans(world, previous, state.player_id);
    crate::network::combat::mounts::release_pilot(world, previous);
    world.player_sessions.remove(&previous);
    world.players.remove(&previous);
    // A dead ship can still be descending in the old slot.
    if !state.dead {
        world.release_unit_slot(previous);
    }
    world.register_core_ship(id, kind);
    state.unit_id = id;
    state.x = x;
    state.y = y;
    state.core_kind = Some(kind);
    state.health = unit_stats(kind).expect("core ship").health;
    state.shield = 0.;
    state.flag = 0.;
    state.payloads.clear();
    state.clear_statuses();
    state.dead = false;
    state.respawn_timer = 0.;
    if matches!(origin, Origin::Core(_)) {
        launch(world, id, player.as_deref_mut(), kind);
    } else {
        world
            .game_state
            .extras
            .weapons
            .insert(id, Armament::new(kind));
    }
    world.players.insert(id, state.clone());
    if let Some(p) = player {
        super::interpolation::reset(world, p, std::time::Instant::now());
        world.player_sessions.insert(id, p.clone());
    }
    world.player_profiles.insert(state.uuid.clone(), state);
    world.persistence_dirty.store(true, Ordering::Relaxed);
    previous
}

fn dock_origin(world: &DynamicWorld, player: &SessionPlayer, kind: i16) -> Option<Origin> {
    match player.controlled_unit {
        ControlledUnit::Core => None,
        ControlledUnit::Building(site) => {
            let rotation = world
                .tiles
                .get(&site)
                .and_then(|b| b.turret.as_deref().map(|t| t.rotation))
                .unwrap_or(0.);
            Some(Origin::Dock {
                x: player.x,
                y: player.y,
                rotation,
            })
        }
        ControlledUnit::Standard(id) => {
            let unit = world.enemies.get(&id)?;
            let (mut x, mut y, rotation) = (unit.x, unit.y, unit.rotation);
            let ship = unit_movement(kind);
            if unit.elevation >= 0.09 && ship.flying {
                let radius = (unit.hit_size() + ship.hit_size) * 0.5;
                let angle = (rotation + 180.).to_radians();
                x += crate::game::arc_cos(angle) * radius;
                y += crate::game::arc_sin(angle) * radius;
            }
            Some(Origin::Dock { x, y, rotation })
        }
    }
}

pub(crate) fn clear(world: &DynamicWorld, player: &mut SessionPlayer) -> Option<i32> {
    if player.controlled_unit != ControlledUnit::Core {
        let state = world.players.get(&player.unit_id)?.clone();
        if state.dead {
            return None;
        }
        // The pilot keeps a docked ship even after losing the last core.
        // With no recorded type the best surviving core supplies a fallback.
        let docked = player.docked_type.or_else(|| {
            let core = best_team_core(world, state.team, player.x, player.y)?;
            core_block_unit_type(core.block)
        });
        if let Some(kind) = docked.filter(|&k| core_unit_dock(k)) {
            if let Some(origin) = dock_origin(world, player, kind) {
                install(world, Some(player), state, origin, kind);
                return None;
            }
        }
    }
    request(world, player)
}

pub(crate) fn request(world: &DynamicWorld, player: &mut SessionPlayer) -> Option<i32> {
    let state = world.players.get(&player.unit_id)?.clone();
    if state.dead {
        return None;
    }
    let core = best_team_core(world, state.team, player.x, player.y);
    request_at(world, player, state, core)
}

/// BuildingControlSelect asks the chosen core. UnitClear uses bestCore.
/// Both requests clear the previous controller even in an incompatible environment.
pub(crate) fn request_at(
    world: &DynamicWorld,
    player: &mut SessionPlayer,
    state: PlayerCombatState,
    core: Option<TeamCore>,
) -> Option<i32> {
    let spawn = core.and_then(|core| spawn_kind(world, core).map(|kind| (core, kind)));
    if let Some((core, kind)) = spawn {
        return Some(install(
            world,
            Some(player),
            state,
            Origin::Core(core),
            kind,
        ));
    }
    if player.controlled_unit == ControlledUnit::Core {
        world.release_unit_slot(player.unit_id);
    }
    // UnitClear leaves the controller even when there is no viable core.
    // Its immediate spawn request remains due on the first eligible tick.
    switch_player_unit(world, player, None);
    clear_input(player);
    world.player_sessions.insert(player.unit_id, player.clone());
    await_core(world, player.unit_id, player.id, (player.x, player.y), 0.);
    None
}

/// A coreless team keeps its elapsed delay. A lone incompatible core is
/// still selected by bestCore, but requestSpawn rejects it on each expiry.
pub(crate) fn advance(world: &DynamicWorld, out: &dyn FrameEmit, id: i32, dt: f32) -> bool {
    let Some((team, x, y)) = world
        .players
        .get(&id)
        .filter(|p| p.dead)
        .map(|p| (p.team, p.x, p.y))
    else {
        return false;
    };
    let Some(core) = best_team_core(world, team, x, y) else {
        return false;
    };
    let kind = spawn_kind(world, core);
    let Some(mut p) = world
        .players
        .get_mut(&id)
        .filter(|p| p.dead && p.team == team)
    else {
        return false;
    };
    p.respawn_timer = (p.respawn_timer - dt).max(0.);
    let expired = p.respawn_timer == 0.;
    if expired && kind.is_none() {
        p.respawn_timer = DELAY;
    }
    let state = p.clone();
    drop(p);
    if let Some(kind) = kind.filter(|_| expired) {
        let mut actor = world.player_sessions.get(&id).map(|s| s.clone());
        let owner = state.player_id;
        install(world, actor.as_mut(), state, Origin::Core(core), kind);
        let mut body = Vec::with_capacity(8);
        if body.write_i(core.position).is_ok() && body.write_i(owner).is_ok() {
            if let Ok(frame) = frame_generated_packet(PLAYER_SPAWN_PACKET_ID, &body, false) {
                out.broadcast(frame);
            }
        }
    } else {
        world.player_profiles.insert(state.uuid.clone(), state);
        world.persistence_dirty.store(true, Ordering::Relaxed);
    }
    true
}

#[cfg(test)]
#[test]
fn respawn_skips_occupied_ids_after_restore_and_rollover() {
    use super::authority_tests::{authority_world, session};
    let world = authority_world();
    world.player_sessions.insert(2_500_000, session(8));
    let counter = &world.next_player_unit_id;
    counter.store(i32::MIN, Ordering::Relaxed);
    assert_eq!(next_id(&world), 2_500_001);
    counter.store(2_999_999, Ordering::Relaxed);
    assert_eq!(next_id(&world), 2_999_999);
    assert_eq!(next_id(&world), 2_500_001);
    // EntityGroup wraps before assigning either of the last two IDs.
    counter.store(i32::MAX, Ordering::Relaxed);
    assert_eq!(next_id(&world), 2_500_001);
}
