//! A downloading player has a selected team and a camera. Their body
//! first joins simulation on the successful confirmation of that stream.
use super::{DynamicWorld, SessionPlayer};
use crate::network::{
    decoders::ClientSnapshot,
    world::{ControlledUnit, PlayerCombatState},
};
use crate::state::strategy::{Joining, Reload};

pub(crate) fn reserve_stream(world: &DynamicWorld, player: &SessionPlayer, team: u8) {
    reserve(world, player, team, None);
}

fn reserve(world: &DynamicWorld, player: &SessionPlayer, team: u8, reload: Option<Box<Reload>>) {
    world.strategy.joining.lock().insert(
        player.unit_id,
        Joining {
            player_id: player.id,
            uuid: player.uuid.clone(),
            team,
            reload,
        },
    );
}

/// WorldReloader removes the player and its unit before sending a new
/// stream. Only the camera, client identity and control sequence survive.
pub(crate) fn reserve_round(
    previous: &DynamicWorld,
    world: &DynamicWorld,
    player: &mut SessionPlayer,
    team: u8,
) {
    let remaining = previous
        .players
        .get(&player.unit_id)
        .filter(|p| p.player_id == player.id && p.dead)
        .map_or(super::DELAY, |p| p.respawn_timer);
    player.unit_id = loop {
        let next = super::next_id(world);
        if !previous.players.contains_key(&next) && !previous.enemies.contains_key(&next) {
            break next;
        }
    };
    let cursor = (player.shooting, player.boosting);
    super::clear_input(player);
    (player.shooting, player.boosting) = cursor;
    player.controlled_unit = ControlledUnit::Core;
    (player.x, player.y) = (0., 0.);
    player.rotation = 90.;
    player.preview_plan_group = -1;
    player.preview_plans.clear();
    player.selection.typing = false;
    reserve(
        world,
        player,
        team,
        Some(Box::new(Reload {
            player: player.clone(),
            remaining,
        })),
    );
}

pub(crate) fn traveling(world: &DynamicWorld, id: i32) -> Option<SessionPlayer> {
    let joining = world.strategy.joining.lock();
    let current = joining.values().find(|stream| stream.player_id == id)?;
    Some(current.reload.as_ref()?.player.clone())
}

pub(crate) fn cancel_stream(world: &DynamicWorld, player: i32, unit: i32) {
    let mut pending = world.strategy.joining.lock();
    if pending.get(&unit).is_some_and(|p| p.player_id == player) {
        pending.remove(&unit);
    }
}

/// While there is only a Player, its camera can influence which of two
/// equally large cores spawns the first ship. There is no unit to modify.
pub(crate) fn sample_camera(player: &mut SessionPlayer, snapshot: &ClientSnapshot) {
    player.last_snapshot = snapshot.snapshot_id;
    player.viewport = snapshot.viewport;
    player.selection = snapshot.selection;
    player.shooting = snapshot.shooting;
    player.boosting = snapshot.boosting;
    player.mouse_x = snapshot.mouse_x;
    player.mouse_y = snapshot.mouse_y;
    player.x = snapshot.x;
    player.y = snapshot.y;
}

/// A dead pilot still controls a camera. Its position selects the nearest
/// eligible core, but must never move the old falling body.
pub(crate) fn sample_while_dead(
    world: &DynamicWorld,
    player: &mut SessionPlayer,
    snapshot: &ClientSnapshot,
) {
    sample_camera(player, snapshot);
    player.building = false;
    player.weapon_aim = None;
    if let Some(mut p) = world
        .players
        .get_mut(&player.unit_id)
        .filter(|p| p.player_id == player.id && p.dead)
    {
        (p.x, p.y) = (player.x, player.y);
    }
}

/// Team assignment takes place at ConnectPacket. Spawn selection uses
/// the cores that still exist at confirmation. Resume saved Oxide profiles
/// on the same team, including their inventory and death timer.
pub(crate) fn activate_profile(
    world: &DynamicWorld,
    player: &mut SessionPlayer,
) -> std::io::Result<()> {
    let stream = {
        let mut pending = world.strategy.joining.lock();
        pending
            .get(&player.unit_id)
            .filter(|p| p.player_id == player.id && p.uuid == player.uuid)
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::Interrupted, "retired world stream")
            })?;
        pending.remove(&player.unit_id).expect("locked reservation")
    };
    let team = stream.team;
    let origin = if player.last_snapshot < 0 {
        (0., 0.)
    } else {
        (player.x, player.y)
    };
    let mut fresh = super::fresh_profile_at(
        world,
        team,
        player.id,
        player.unit_id,
        player.uuid.clone(),
        origin,
    );
    if let Some(reload) = stream.reload {
        // A second ConnectConfirm adds the player but bypasses the
        // instant spawn reserved for a new connection.
        (fresh.x, fresh.y) = origin;
        fresh.core_kind = None;
        super::retire_avatar(&mut fresh, reload.remaining);
        publish(world, player, fresh);
        return Ok(());
    }
    let no_spawn = fresh.dead;
    let existing = world
        .player_profiles
        .get(&player.uuid)
        .filter(|p| p.team == team)
        .map(|profile| profile.clone());
    let launching = existing.is_none() && !no_spawn;
    if existing.is_none()
        && no_spawn
        && super::best_team_core(world, team, origin.0, origin.1).is_none()
    {
        // The initial spawn is already due if no core exists yet.
        fresh.respawn_timer = 0.;
    }
    let mut profile = existing.unwrap_or(fresh);
    profile.player_id = player.id;
    profile.unit_id = player.unit_id;
    let kind = crate::network::combat::avatar::core_ship_type(world, &profile);
    profile.core_kind = Some(kind);
    if !profile.payloads.is_empty() {
        let used: f32 = profile
            .payloads
            .iter()
            .map(crate::network::economy::payload::payload_used_of)
            .sum();
        if profile.dead || used > crate::network::economy::payload::payload_capacity(kind) + 0.001 {
            profile.payloads.clear();
        }
    }
    if no_spawn {
        super::join_without_core(&mut profile);
    }
    if launching {
        super::launch(world, profile.unit_id, Some(player), kind);
    }
    publish(world, player, profile);
    Ok(())
}

fn publish(world: &DynamicWorld, player: &mut SessionPlayer, profile: PlayerCombatState) {
    player.x = profile.x;
    player.y = profile.y;
    world
        .player_profiles
        .insert(profile.uuid.clone(), profile.clone());
    world.players.insert(profile.unit_id, profile);
    world
        .persistence_dirty
        .store(true, std::sync::atomic::Ordering::Relaxed);
}
