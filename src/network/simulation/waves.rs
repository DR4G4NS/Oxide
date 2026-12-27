//! Enemy/wave status + attack passes.

use crate::network::{
    combat::{
        abilities, aim, attack_elimination_winner,
        enemy::{hostile_unit_count, spawn_wave},
        kill_enemy,
    },
    economy::simulate_navanax_suppression,
    wire::bootstrap::emit_game_over_packet_with_winner,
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
    let mut changed = false;
    for id in world.active_unit_ids() {
        let Some(mut unit) = world.enemies.get_mut(&id) else {
            continue;
        };

        changed |=
            crate::network::units::tick_unit_statuses_with_floor(&mut unit, world, delta_ticks);
        if unit.health <= 0.0 {
            dead.push(id);
            continue;
        }
        abilities::prepare_pulse(&mut unit);
        let kind = unit.unit_type;
        drop(unit);
        abilities::status_field(world, id, kind, delta_ticks);
    }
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
    if !world.game_state.is_active() || world.game_state.game_over.load(Ordering::Relaxed) {
        return (false, Vec::new(), Vec::new());
    }

    // ASTRA W01: flags, not GameMode, decide the clock and the spawn. Sandbox
    // still simulates units; `waveTimer` is the only auto-countdown gate.
    // Manual `waves` / AdminRequest set wavetime to 0 and must fire one wave
    // when `waves` is on, even with `waveTimer=false`.
    let (waves_enabled, wave_timer, wait_enemies, win_wave, can_game_over) = {
        let rules = world.wave_rules.read();
        (
            rules.waves_enabled,
            rules.wave_timer,
            rules.wait_enemies,
            rules.win_wave,
            rules.can_game_over,
        )
    };
    let hostiles = hostile_unit_count(world);
    let wave = world.game_state.wave.load(Ordering::Relaxed);
    let freeze_clock = hostiles > 0 && (wait_enemies || (win_wave > 0 && wave >= win_wave as u32));
    let should_spawn = waves_enabled && {
        if wave_timer {
            if freeze_clock {
                false
            } else {
                let mut time = world.game_state.wave_time.write();
                *time = (*time - delta_ticks).max(0.0);
                *time <= 0.0
            }
        } else {
            *world.game_state.wave_time.read() <= 0.0
        }
    };
    if should_spawn {
        spawn_wave(world, out);
    }

    // ASTRA W06: wave-count victory is inside canGameOver, requires waves,
    // waits until WaveSpawner.isSpawning() (121 ticks) is false, and uses
    // isEnemy() counts — not every unit on waveTeam.
    let attack_mode = world.wave_rules.read().attack_mode;
    let spawning = *world.game_state.simulation_time.read()
        < f32::from_bits(
            world
                .game_state
                .extras
                .spawner_until
                .load(Ordering::Relaxed),
        );
    if can_game_over
        && waves_enabled
        && !attack_mode
        && win_wave > 0
        && wave >= win_wave as u32
        && hostile_unit_count(world) == 0
        && !spawning
    {
        world.game_state.game_over.store(true, Ordering::Relaxed);
        emit_game_over_packet_with_winner(world, out, world.wave_rules.read().default_team);
    }

    if attack_mode
        && can_game_over
        && *world.game_state.mode.read() != crate::state::game_state::GameMode::Sandbox
    {
        if let Some(winner) = attack_elimination_winner(world) {
            if !world.game_state.game_over.swap(true, Ordering::Relaxed) {
                emit_game_over_packet_with_winner(world, out, winner);
            }
        }
    }

    simulate_aegires_energy_fields(world, out, delta_ticks);
    simulate_navanax_suppression(world, delta_ticks);
    let mut exploded = Vec::new();
    let mut lanes = aim::command::wave::Lanes::new(world);
    // A beam may destroy another unit immediately. Re-read each body
    // when its turn arrives so an earlier kill is never undone by a stale copy.
    for id in world.active_unit_ids() {
        let Some(mut enemy) = world.enemies.get(&id).map(|u| u.clone()) else {
            continue;
        };
        // Allied, player and logic movement already ran. Only the autonomous
        // wave controller integrates velocity here. Either way, finish local
        // abilities before the next body can consume the same liquid or fire.
        let controlled = enemy.entity_class == 39
            || matches!(
                enemy.authority,
                crate::network::world::UnitAuthority::Player { .. }
                    | crate::network::world::UnitAuthority::Logic { .. }
            )
            || crate::network::units::controller::unit_is_player_controlled(world, enemy.id)
            || crate::network::units::unit_uses_command_ai(Some(world), &enemy);
        if controlled && !crate::network::units::terrain::ensure_passable(world, out, &mut enemy) {
            continue;
        }
        if !controlled
            && !super::units::builder::autonomous(world, out, &enemy, delta_ticks)
            && aim::command::wave::drive(world, out, &mut lanes, enemy, delta_ticks)
        {
            exploded.push(id);
        }
        abilities::finish_turn(world, out, id, delta_ticks);
    }
    // Autonomous guns normally run in mount order. Controllers that
    // skipped weapon updates still need their point defense turn.
    simulate_enemy_point_defense(world, out, delta_ticks);
    // A missile created by a weapon joins the tail of the current
    // entity group. Both immediate and delayed shots move in this tick.
    crate::network::combat::unit_combat::simulate_missile_units(world, out, delta_ticks);
    for id in exploded {
        kill_enemy(world, out, id);
    }
    world
        .game_state
        .enemies_count
        .store(hostile_unit_count(world), Ordering::Relaxed);
    // Hits dispatch their own health and destruction frames.
    (true, Vec::new(), Vec::new())
}
