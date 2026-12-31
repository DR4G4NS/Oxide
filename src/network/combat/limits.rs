//! A failed Unit.add cap check and an incompatible environment both
//! schedule a direct destruction. These are not ordinary health deaths.
use super::{abilities, avatar, damage, destruction, enemy::refresh_hostiles, mounts};
use crate::game::unit_types::{
    core_block_unit_type, unit_stats, unit_supports_env, unit_type_use_unit_cap,
};
use crate::network::{
    economy::{team_unit_cap, team_unit_count},
    outbound::FrameEmit,
    protocol::{UNIT_CAP_DEATH_PACKET_ID, UNIT_DESTROY_PACKET_ID, UNIT_ENV_DEATH_PACKET_ID},
    units::respawn,
    wire::encode::frame_generated_packet,
    world::{ControlledUnit, DynamicWorld},
};
use std::collections::HashMap;

/// A wave, a reinforcement and SpawnDeathAbility all call Unit.add
/// directly. This check is separate from Units.canCreate (which checks
/// bans even for a type whose supply is below the cap). Resolve available
/// slots once for a batch of a single type before constructing its members.
pub(crate) struct Additions {
    remaining: usize,
}

impl Additions {
    pub(crate) fn new(w: &DynamicWorld, team: u8, kind: i16) -> Self {
        let cap = team_unit_cap(w, team);
        let remaining =
            if cap == i32::MAX || !unit_type_use_unit_cap(kind) || w.wave_rules.read().editor {
                usize::MAX
            } else {
                (cap as usize).saturating_sub(team_unit_count(w, team, kind))
            };
        Self { remaining }
    }

    pub(crate) fn added(&mut self, w: &DynamicWorld, out: &dyn FrameEmit, id: i32) {
        if self.remaining > 0 {
            self.remaining -= 1;
        } else {
            notify(out, UNIT_CAP_DEATH_PACKET_ID, id);
            w.game_state.extras.pending_cap_deaths.lock().push(id);
        }
    }
}

/// Rebuild the per-team counts in native insertion order. Unit.add counts
/// each body once. Nested passengers are counted later by updateTeamStats.
/// Lowering the cap during play never purges an existing formation.
pub(crate) fn native_caps(w: &DynamicWorld, out: &dyn FrameEmit) -> bool {
    let rules = w.wave_rules.read();
    if rules.editor || rules.disable_unit_cap {
        return false;
    }
    drop(rules);
    let mut caps = HashMap::new();
    let mut counts = HashMap::new();
    let mut excess = Vec::new();
    for id in w.active_unit_ids() {
        let Some((team, kind, exempt)) = w
            .enemies
            .get(&id)
            .map(|u| (u.team, u.unit_type, u.spawned_by_core))
        else {
            continue;
        };
        if !unit_type_use_unit_cap(kind) {
            continue;
        }
        let cap = *caps.entry(team).or_insert_with(|| team_unit_cap(w, team));
        let count = counts.entry((team, kind)).or_insert(0);
        if *count >= cap && !exempt {
            notify(out, UNIT_CAP_DEATH_PACKET_ID, id);
            excess.push(id);
        } else {
            *count += 1;
        }
    }
    if excess.is_empty() {
        return false;
    }
    w.game_state.extras.pending_cap_deaths.lock().extend(excess);
    true
}

/// The map reader and the first world stream still contain these units.
/// Drain once, including when gameplay starts paused. A changed cap must
/// not cancel prior add failures or evict previously admitted units.
pub(crate) fn drain_cap_deaths(w: &DynamicWorld, out: &dyn FrameEmit) -> bool {
    let ids = std::mem::take(&mut *w.game_state.extras.pending_cap_deaths.lock());
    if ids.is_empty() {
        return false;
    }
    for id in ids {
        destroy(w, out, id);
    }
    refresh_hostiles(w);
    w.persistence_dirty
        .store(true, std::sync::atomic::Ordering::Relaxed);
    true
}

/// The regular-unit pass already has a stable order. Core avatars are
/// separate entries in Oxide and must not be counted a second time while
/// their player is driving a vehicle or building.
pub(crate) fn environment(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    env: i32,
    mut unsupported: Vec<Posted>,
    dt: f32,
) -> bool {
    // The common case needs no player scan. Never hold a session guard
    // while looking up that pilot's current combat state.
    if (339..=344)
        .filter_map(core_block_unit_type)
        .all(|kind| unit_supports_env(kind, env))
    {
        return finish(w, out, unsupported);
    }
    let mut avatars = w
        .player_sessions
        .iter()
        .filter(|p| p.controlled_unit == ControlledUnit::Core)
        .map(|p| (p.id, p.unit_id))
        .collect::<Vec<_>>();
    avatars.retain(|&(owner, id)| {
        w.players.get(&id).is_some_and(|p| {
            p.player_id == owner
                && !p.dead
                && p.health > 0.
                && !unit_supports_env(avatar::core_ship_type(w, &p), env)
        })
    });
    avatars.sort_unstable();
    for (_, id) in avatars {
        unsupported.push(reject(w, out, id, false, dt));
    }
    finish(w, out, unsupported)
}

/// PayloadComp removes the passenger from the supply count before
/// Unit.add restores it. A full team may unload. An intervening rule
/// change can leave this type over the new limit.
pub(crate) fn passenger(w: &DynamicWorld, id: i32) -> Option<Vec<u8>> {
    let (team, kind) = w
        .enemies
        .get(&id)
        .filter(|u| !u.spawned_by_core && u.health > 0.)
        .map(|u| (u.team, u.unit_type))?;
    if !unit_type_use_unit_cap(kind) || w.wave_rules.read().editor {
        return None;
    }
    let cap = team_unit_cap(w, team);
    if cap == i32::MAX || team_unit_count(w, team, kind) <= cap as usize {
        return None;
    }
    w.game_state.extras.pending_cap_deaths.lock().push(id);
    notification(UNIT_CAP_DEATH_PACKET_ID, id).ok()
}

fn notification(reason: u8, id: i32) -> std::io::Result<Vec<u8>> {
    let mut reference = [2; 5];
    reference[1..].copy_from_slice(&id.to_be_bytes());
    frame_generated_packet(reason, &reference, false)
}

fn notify(out: &dyn FrameEmit, reason: u8, id: i32) {
    if let Ok(frame) = notification(reason, id) {
        out.broadcast(frame);
    }
}

pub(crate) struct Posted {
    id: i32,
    destroyed: bool,
}

/// UnitEnvDeath marks the body dead before the fall check in Unit.update.
/// A grounded unit is destroyed immediately. The already posted destroy
/// call is still sent, but the removed ID must not produce a second kill.
pub(crate) fn reject(
    w: &DynamicWorld,
    out: &dyn FrameEmit,
    id: i32,
    landed: bool,
    dt: f32,
) -> Posted {
    notify(out, UNIT_ENV_DEATH_PACKET_ID, id);
    destruction::wrecks::sample_fall(w, dt);
    if landed {
        destroy(w, out, id);
    }
    Posted {
        id,
        destroyed: landed,
    }
}

fn finish(w: &DynamicWorld, out: &dyn FrameEmit, pending: Vec<Posted>) -> bool {
    if pending.is_empty() {
        return false;
    }
    for Posted { id, destroyed } in pending {
        if destroyed {
            if let Ok(frame) =
                frame_generated_packet(UNIT_DESTROY_PACKET_ID, &id.to_be_bytes(), false)
            {
                out.broadcast(frame);
            }
        } else {
            destroy(w, out, id);
        }
    }
    refresh_hostiles(w);
    true
}

fn destroy(w: &DynamicWorld, out: &dyn FrameEmit, id: i32) {
    let unit = if let Some(unit) = damage::remove_body(w, id) {
        unit
    } else if let Some(unit) = avatar::body(w, id) {
        respawn::lose_avatar(w, id);
        unit
    } else {
        return;
    };
    destruction::forced(w, out, &unit);
    mounts::on_death(w, out, &unit);
    abilities::spawn_on_death(w, out, &unit);
    w.clear_unit_runtime(id);
    w.release_unit_slot(id);
}

pub(crate) fn unsupported(kind: i16, env: i32) -> bool {
    !unit_supports_env(kind, env) && unit_stats(kind).is_some_and(|s| s.killable)
}
