//! Full controller turns, including movement, visual facing, weapon
//! tracking, boost transitions and activation of real mounts.
use super::*;
use crate::{
    game::{content::unit_movement, unit_types::unit_stats},
    network::{
        combat::{aim, mounts},
        simulation::{
            simulate_allied_units, simulate_logic_control_leases, simulate_unit_elevation,
        },
        units::collision,
        world::EnemyUnit,
    },
};

fn commands(step: usize, stationary: bool) -> &'static [&'static str] {
    match step {
        0 if stationary => &["idle 0 0 0", "target 20 16 1"],
        0 => &["move 24 16 0", "target 20 16 1"],
        9 => &["boost 1 0 0"],
        15 => &["target 20 21 0"],
        20 => &["target 22 16 1"],
        24 if !stationary => &["approach 7 19 2.25"],
        30 => &["boost 0 0 0"],
        39 => &["target 6 17 1"],
        49 => &["target 21 17 0", "idle 0 0 0"],
        54 => &["boost 1 0 0"],
        59 => &["target 6 15 1"],
        64 if !stationary => &["move 15 8 0"],
        69 => &["boost 0 0 0"],
        80 => &["stop 0 0 0", "target 16 5 1"],
        91 => &["target 19 13 0"],
        97 if !stationary => &["approach 15 14 4"],
        101 => &["target 14 19 1"],
        119 => &["stop 0 0 0"],
        _ => &[],
    }
}

fn trace(data: &mut Vec<u8>, version: SimulationVersion, kind: i16, mode: u8) -> [usize; 4] {
    let mut world = controller_tests::processor_world();
    world.game_state.simulation_version = version;
    let view = WorldView {
        world: &world,
        processor_pos: (2 << 16) | 2,
        out: &NOOP,
    };
    let s = unit_stats(kind).unwrap();
    let id = 1340 + i32::from(kind);
    let u = EnemyUnit {
        id,
        unit_type: kind,
        team: 1,
        entity_class: s.entity_class,
        health: s.health,
        move_speed: s.speed,
        elevation: f32::from(unit_movement(kind).flying),
        x: 96.,
        y: 128.,
        rotation: 0.,
        velocity_x: if mode == 5 { 0.75 } else { 0. },
        velocity_y: if mode == 5 { -0.35 } else { 0. },
        status_effect: -1,
        ..Default::default()
    };
    world.enemies.insert(id, u);
    world.register_unit_group(id);
    data.write_s(kind).unwrap();
    data.write_b(mode).unwrap();
    let mut counts = [0; 4];
    for step in 0..128 {
        let dt = if matches!(mode, 1 | 4) {
            [0.25, 1.25, 0.5, 2.][step % 4]
        } else {
            1.
        };
        let script: &[&str] = if mode == 5 {
            match step {
                0 => &["target 17 16 0"],
                12 => &["target 17 16 1"],
                87 => &["target 12 22 0"],
                _ => &[],
            }
        } else if mode >= 3 {
            match step {
                0 => &["boost 1 0 0", "target 17 16 1"],
                21 | 67 => &["boost 0 0 0"],
                48 => &["boost 1 0 0"],
                110 => &["target 17 16 0"],
                _ => &[],
            }
        } else {
            commands(step, mode == 2)
        };
        data.write_f(dt).unwrap();
        data.write_b(script.len() as u8).unwrap();
        for cmd in script {
            data.write_utf(cmd).unwrap();
            controller_tests::issue(&view, id, &format!("ucontrol {cmd} 0 0"));
        }
        *world.game_state.simulation_time.write() += dt;
        mounts::advance_scheduled(&world, &NOOP, dt);
        simulate_logic_control_leases(&world, dt);
        collision::sample_motion(&world, dt);
        crate::network::simulation::simulate_enemy_statuses(&world, &NOOP, dt);
        simulate_allied_units(&world, &NOOP, dt);
        simulate_unit_elevation(&world, dt);
        let u = world.enemies.get(&id).unwrap().clone();
        let (x, y) = aim::focus(&world, id, None);
        for value in [
            u.x,
            u.y,
            u.velocity_x,
            u.velocity_y,
            u.rotation,
            u.elevation,
            x,
            y,
        ] {
            data.write_f(value).unwrap();
        }
        let shoot = aim::firing(&world, &u, None);
        data.write_bool(shoot).unwrap();
        counts[0] += 1;
        counts[1] += usize::from(shoot);
        counts[2] += usize::from(s.can_boost && u.elevation >= 0.09);
        let arm = world.game_state.extras.weapons.get(&id);
        let guns = arm.as_ref().map_or(&[][..], |a| a.mounts.as_slice());
        data.write_b(guns.len() as u8).unwrap();
        for m in guns {
            data.write_bool(m.command.rotate).unwrap();
            data.write_bool(m.command.shoot).unwrap();
            for f in [
                m.command.aim.0,
                m.command.aim.1,
                m.rotation,
                m.warmup,
                m.reload,
            ] {
                data.write_f(f).unwrap();
            }
            data.write_i(m.shots).unwrap();
            if step == 127 {
                counts[3] += m.shots as usize;
            }
        }
    }
    counts
}

#[test]
fn logic_controller_turns_combine_movement_boost_aim_and_launches() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut counts = [0; 4];
        for kind in [0, 5, 6, 7, 8, 15, 16, 17, 21, 23, 45, 58, 59, 60] {
            let modes = if unit_stats(kind).unwrap().can_boost {
                5
            } else {
                3
            };
            for mode in (0..modes).chain([5]) {
                let sample = trace(&mut data, version, kind, mode);
                for (n, extra) in counts.iter_mut().zip(sample) {
                    *n += extra;
                }
            }
        }
        assert_eq!(counts, [8192, 3633, 1206, 129], "{}", version.name());
        if let Some(dir) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("logic-pilots-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}
