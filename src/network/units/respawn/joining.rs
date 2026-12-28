//! A downloading player has a selected team and a camera. Their body
//! first joins simulation on the successful confirmation of that stream.
use super::{DynamicWorld, SessionPlayer};
use crate::network::decoders::ClientSnapshot;

pub(crate) fn reserve_stream(world: &DynamicWorld, player: &SessionPlayer, team: u8) {
    world.strategy.joining.lock().insert(
        player.unit_id,
        crate::state::strategy::Joining {
            player_id: player.id,
            uuid: player.uuid.clone(),
            team,
        },
    );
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
    let team = {
        let mut pending = world.strategy.joining.lock();
        let team = pending
            .get(&player.unit_id)
            .filter(|p| p.player_id == player.id && p.uuid == player.uuid)
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::Interrupted, "retired world stream")
            })?
            .team;
        pending.remove(&player.unit_id);
        team
    };
    let origin = if player.last_snapshot < 0 {
        (0., 0.)
    } else {
        (player.x, player.y)
    };
    let fresh = super::fresh_profile_at(
        world,
        team,
        player.id,
        player.unit_id,
        player.uuid.clone(),
        origin,
    );
    let no_spawn = fresh.dead;
    let existing = world
        .player_profiles
        .get(&player.uuid)
        .filter(|p| p.team == team)
        .map(|profile| profile.clone());
    let launching = existing.is_none() && !no_spawn;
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
    player.x = profile.x;
    player.y = profile.y;
    world
        .player_profiles
        .insert(profile.uuid.clone(), profile.clone());
    world.players.insert(profile.unit_id, profile);
    world
        .persistence_dirty
        .store(true, std::sync::atomic::Ordering::Relaxed);
    Ok(())
}
