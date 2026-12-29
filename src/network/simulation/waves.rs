//! Enemy/wave status + attack passes.

use crate::network::{
    combat::{
        abilities, aim,
        enemy::{hostile_unit_count, spawn_wave},
        kill_enemy,
    },
    economy::simulate_navanax_suppression,
    world::DynamicWorld,
};
use std::sync::atomic::Ordering;

pub use crate::network::combat::abilities::energy::advance as simulate_aegires_energy_fields;

pub use crate::network::combat::mounts::defense::update as simulate_enemy_point_defense;

pub fn simulate_enemy_statuses(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) -> bool {
    let mut dead = Vec::new();
    let mut unsupported = Vec::new();
    let env = world.wave_rules.read().env;
    let mut changed = false;
    let mut active = world.updating_unit_ids();
    let mut index = 0;
    while index < active.len() {
        let id = active[index];
        index += 1;
        let Some(mut unit) = world.enemies.get_mut(&id) else {
            continue;
        };

        changed |=
            crate::network::units::tick_unit_statuses_with_floor(&mut unit, world, delta_ticks);
        if unit.health <= 0.0 {
            dead.push(id);
            continue;
        }
        if crate::network::combat::limits::unsupported(unit.unit_type, env) {
            // The walk sound precedes the environment check. Removed bodies
            // will miss the normal chassis pass later in this update.
            crate::network::units::terrain::sample_walk(world, &unit);
            let landed = crate::game::unit_types::unit_stats(unit.unit_type)
                .is_some_and(|s| unit.elevation - s.fall_speed * delta_ticks < 0.001);
            drop(unit);
            unsupported.push(crate::network::combat::limits::reject(
                world,
                out,
                id,
                landed,
                delta_ticks,
            ));
            if landed {
                index -= 1;
                active.swap_remove(index);
            }
            continue;
        }
        if unit.spawned_by_core
            && !crate::network::units::controller::unit_is_player_controlled(world, id)
        {
            // A native save can contain a core avatar whose player is no
            // longer connected. UnitComp despawns it without kill effects.
            drop(unit);
            if world.enemies.remove(&id).is_some() {
                world.unregister_unit_group(id);
                // Groups.unit revisits this slot immediately after removal.
                index -= 1;
                active.swap_remove(index);
                crate::network::units::detach_unit_control(world, id);
                if let Ok(frame) = crate::network::economy::encode_unit_despawn_frame_legacy(id) {
                    out.broadcast(frame);
                }
                changed = true;
            }
            continue;
        }
        abilities::prepare_pulse(&mut unit);
        let kind = unit.unit_type;
        let resumed = unit.restored_activity.as_ref().map(|_| unit.clone());
        drop(unit);
        if let Some(snapshot) = resumed {
            changed |= crate::network::units::activity::advance(world, &snapshot, delta_ticks);
        }
        abilities::status_field(world, id, kind, delta_ticks);
    }
    changed |=
        crate::network::combat::limits::environment(world, out, env, unsupported, delta_ticks);
    for id in dead {
        kill_enemy(world, out, id);
    }
    changed
}

/// P1-B2: official `StatusComp.update` for every live unit before movement
/// and weapons (`Groups.unit.update` precedes `Groups.bullet.collide`).
pub fn simulate_waves_and_enemies(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) -> (bool, Vec<i32>, Vec<(i32, f32)>) {
    run(world, out, delta_ticks, false)
}

/// The scheduler owns the complete non-editor unit group. Public simulation
/// helpers can still advance just the autonomous controllers in isolation.
pub(super) fn live(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) -> (bool, Vec<i32>, Vec<(i32, f32)>) {
    run(world, out, delta_ticks, true)
}

fn run(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
    live: bool,
) -> (bool, Vec<i32>, Vec<(i32, f32)>) {
    if !world.game_state.is_active() {
        return (false, Vec::new(), Vec::new());
    }

    // ASTRA W01: flags, not GameMode, decide the clock and the spawn. Sandbox
    // still simulates units; `waveTimer` is the only auto-countdown gate.
    // The compatibility console command `waves` can set wavetime to zero.
    // Waiting prevents a decrement, not dispatch of a wave already due.
    let (waves_enabled, wave_timer, wait_enemies, win_wave) = {
        let rules = world.wave_rules.read();
        (
            rules.waves_enabled,
            rules.wave_timer,
            rules.wait_enemies,
            rules.win_wave,
        )
    };
    let hostiles =
        (*world.strategy.frame_hostiles.lock()).unwrap_or_else(|| hostile_unit_count(world));
    let wave = world.game_state.wave.load(Ordering::Relaxed);
    let freeze_clock = hostiles > 0 && (wait_enemies || (win_wave > 0 && wave >= win_wave as u32));
    let should_spawn = waves_enabled && {
        if wave_timer && !freeze_clock && !world.game_state.game_over.load(Ordering::Relaxed) {
            let mut time = world.game_state.wave_time.write();
            *time = (*time - delta_ticks).max(0.0);
            *time <= 0.0
        } else {
            *world.game_state.wave_time.read() <= 0.0
        }
    };
    if should_spawn {
        spawn_wave(world, out);
    }

    simulate_aegires_energy_fields(world, out, delta_ticks);
    simulate_navanax_suppression(world, delta_ticks);
    let mut exploded = Vec::new();
    let mut lanes = aim::command::wave::Lanes::new(world);
    let mut pilots = std::collections::HashMap::new();
    if live {
        for p in world.player_sessions.iter() {
            let body = match p.controlled_unit {
                crate::network::world::ControlledUnit::Core => p.unit_id,
                crate::network::world::ControlledUnit::Standard(id) => id,
                crate::network::world::ControlledUnit::Building(_) => continue,
            };
            pilots.insert(body, p.unit_id);
        }
    }
    // A beam can destroy a unit immediately, while pickup swaps the final
    // body into its slot. A launcher appended here can still fly this tick.
    let mut turn = |id| {
        let pilot = pilots.get(&id).and_then(|key| {
            world
                .player_sessions
                .get(key)
                .filter(|p| {
                    p.controlled_unit.building_position().is_none()
                        && p.controlled_unit.standard_id().unwrap_or(p.unit_id) == id
                })
                .map(|p| p.clone())
        });
        let piloted = if live {
            // The payload component runs for possessed carriers too.
            super::units::allied_turn(world, out, delta_ticks, id, pilot.is_some());
            if let Some(p) = pilot {
                super::units::controlled_turn(world, out, delta_ticks, p);
                true
            } else {
                false
            }
        } else {
            crate::network::units::controller::unit_is_player_controlled(world, id)
        };
        let Some(mut enemy) = world.enemies.get(&id).map(|u| u.clone()) else {
            return;
        };
        let controlled = enemy.entity_class == 39
            || matches!(
                enemy.authority,
                crate::network::world::UnitAuthority::Player { .. }
                    | crate::network::world::UnitAuthority::Logic { .. }
            )
            || piloted
            || crate::network::units::unit_uses_command_ai(Some(world), &enemy);
        if controlled && !crate::network::units::terrain::ensure_passable(world, out, &mut enemy) {
            return;
        }
        if live && enemy.entity_class == 39 {
            crate::network::combat::unit_combat::missile_turn(world, out, delta_ticks, enemy);
        } else if !controlled
            && !super::units::builder::autonomous(world, out, &enemy, delta_ticks)
            && aim::command::wave::drive(world, out, &mut lanes, enemy, delta_ticks)
        {
            exploded.push(id);
        }
        abilities::finish_turn(world, out, id, delta_ticks);
    };
    if live {
        crate::network::combat::update_unit_group(world, out, delta_ticks, turn);
    } else {
        for id in world.updating_unit_ids() {
            turn(id);
        }
    }
    // Autonomous guns normally run in mount order. Controllers that
    // skipped weapon updates still need their point defense turn.
    simulate_enemy_point_defense(world, out, delta_ticks);
    // A missile created by a weapon joins the tail of the current
    // entity group. Both immediate and delayed shots move in this tick.
    if !live && !world.wave_rules.read().editor {
        crate::network::combat::unit_combat::simulate_missile_units(world, out, delta_ticks);
    }
    for id in exploded {
        kill_enemy(world, out, id);
    }
    world
        .game_state
        .enemies_count
        .store(hostile_unit_count(world), Ordering::Relaxed);
    super::outcome::check(world, out, Some(hostiles));
    // Preserve the public result shape. Damage queues the position in the
    // world. Destruction notifications are sent during hit resolution.
    (true, Vec::new(), Vec::new())
}
