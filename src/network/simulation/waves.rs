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

pub use super::statuses::simulate_enemy_statuses;

pub fn simulate_waves_and_enemies(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) -> (bool, Vec<i32>, Vec<(i32, f32)>) {
    run(world, out, delta_ticks, false)
}

/// The scheduler owns the complete non-editor unit group. Public simulation
/// helpers can still advance just the autonomous controllers in isolation.
pub(crate) fn live(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) -> (bool, Vec<i32>, Vec<(i32, f32)>) {
    run(world, out, delta_ticks, true)
}

/// Resolve the physical body in the live group. A session slot can
/// refer to a core ship or to a separately registered standard unit.
pub(super) fn player_work<'a>(
    world: &'a DynamicWorld,
    out: &'a dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) -> impl Fn(i32) -> Option<crate::network::world::SessionPlayer> + 'a {
    let mut pilots = std::collections::HashMap::new();
    for p in world.player_sessions.iter() {
        let body = match p.controlled_unit {
            crate::network::world::ControlledUnit::Core => p.unit_id,
            crate::network::world::ControlledUnit::Standard(id) => id,
            crate::network::world::ControlledUnit::Building(_) => continue,
        };
        pilots.insert(body, p.unit_id);
    }
    let now = std::time::Instant::now();
    move |id| {
        let mut pilot = pilots.get(&id).and_then(|key| {
            world
                .player_sessions
                .get(key)
                .filter(|p| {
                    p.controlled_unit.building_position().is_none()
                        && p.controlled_unit.standard_id().unwrap_or(p.unit_id) == id
                })
                .map(|p| p.clone())
        });
        // A remote builder validates the front plan before mining. Core
        // capacity is shared with every following unit on this pass.
        if let Some(p) = &mut pilot {
            crate::network::buildings::construction::player_turn(world, out, p, delta_ticks);
            crate::network::units::mining::player::tick(world, out, p, delta_ticks);
            // PayloadComp follows mining and sees the ship before remote
            // interpolation. Registration order also breaks ties between
            // two guns appending projectiles on the same tick.
            crate::network::economy::payload::flight::pilot(world, out, id, delta_ticks);
            crate::network::units::interpolation::apply_pose(world, p, now);
        }
        pilot
    }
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

    let mut statuses = if live {
        abilities::decay(world, delta_ticks);
        Some(super::statuses::StatusTicks::new(world, out, delta_ticks))
    } else {
        simulate_aegires_energy_fields(world, out, delta_ticks);
        simulate_navanax_suppression(world, delta_ticks);
        None
    };
    let mut exploded = Vec::new();
    let mut lanes = aim::command::wave::Lanes::new(world);
    let work = live.then(|| player_work(world, out, delta_ticks));
    // A beam can destroy a unit immediately, while pickup swaps the final
    // body into its slot. A launcher appended here can still fly this tick.
    let mut cargo = crate::network::units::cargo::Turns::default();
    let mut landings = crate::network::units::terrain::LandingPass::default();
    let mut turn = |id| {
        let pilot = work.as_ref().and_then(|apply| apply(id));
        if statuses.as_mut().is_some_and(|ticks| !ticks.turn(id, true)) {
            return;
        }
        let occupied = if live {
            if let Some(p) = pilot {
                super::units::controlled_turn(world, out, delta_ticks, p);
                true
            } else {
                let Some(unit) = world.enemies.get(&id).map(|u| u.clone()) else {
                    return;
                };
                // If LogicAI resets during this turn, the replacement AI
                // first gets to act on the next pass through Groups.unit.
                let was_logic = matches!(
                    unit.authority,
                    crate::network::world::UnitAuthority::Logic { .. }
                );
                super::units::allied_turn(
                    world,
                    out,
                    delta_ticks,
                    unit,
                    super::units::Slot::Live,
                    &mut landings,
                    Some(&mut lanes),
                );
                was_logic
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
            || occupied
            || crate::network::units::unit_uses_command_ai(Some(world), &enemy);
        if controlled && !crate::network::units::terrain::ensure_passable(world, out, &mut enemy) {
            return;
        }
        if live && enemy.unit_type == 62 {
            cargo.update(world, out, &enemy, delta_ticks);
        } else if live && enemy.unit_type == 63 && enemy.tether.is_some() {
            crate::network::economy::fly_assembler_drone(world, out, id, delta_ticks);
        } else if live && enemy.unit_type == crate::network::buildings::dummy::UNIT {
            crate::network::buildings::dummy::motion(world, out, enemy, delta_ticks);
        } else if live && enemy.entity_class == 39 {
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
        if let Some(statuses) = statuses {
            statuses.finish();
        }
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
    crate::network::combat::enemy::refresh_hostiles(world);
    super::outcome::check(world, out, Some(hostiles));
    // Preserve the public result shape. Damage queues the position in the
    // world. Destruction notifications are sent during hit resolution.
    (true, Vec::new(), Vec::new())
}
