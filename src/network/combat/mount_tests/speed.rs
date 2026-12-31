//! Weapon velocity thresholds must use the same source as the controller.
use super::*;
use crate::{
    game::mounts::weapon_mounts,
    state::{game_state::MotionSample, weapons::Command},
};

fn samples(limit: f32) -> [(f32, f32); 8] {
    [
        (0., 0.),
        (limit * 0.25, -limit * 0.25),
        (f32::from_bits(limit.to_bits() - 1), 0.),
        (0., -limit),
        (f32::from_bits(limit.to_bits() + 1), 0.),
        (limit * 0.6, limit * 0.8),
        (-limit * 0.9, limit * 0.33),
        (limit, limit),
    ]
}

#[test]
fn minimum_shoot_speed_uses_displacement_for_ai_and_velocity_for_players() {
    let mut data = Vec::new();
    let mut counts = [0; 4];
    let command = Command {
        aim: (192., 80.),
        rotate: true,
        shoot: true,
    };
    for kind in [15, 16, 23] {
        let (world, _) = tests::test_world();
        let mut unit = tests::enemy_unit(41);
        unit.unit_type = kind;
        unit.team = 1;
        unit.x = 80.;
        unit.y = 80.;
        unit.elevation = 1.;
        let limit = weapon_mounts(kind)[0].min_shoot_velocity;
        assert!(limit > 0.);
        for dt in [0.125, 1. / 3., 0.75, 1., 1.6, 2.5] {
            for (vx, vy) in samples(limit) {
                (unit.velocity_x, unit.velocity_y) = (vx, vy);
                for (dx, dy) in samples(limit * dt) {
                    let mut outcomes = 0;
                    for remote in [false, true] {
                        let extras = &world.game_state.extras;
                        extras.weapons.remove(&41);
                        extras.rounds.lock().clear();
                        world.projectiles.clear();
                        world.enemies.insert(unit.id, unit.clone());
                        extras.unit_motion.lock().insert(
                            unit.id,
                            MotionSample {
                                position: (unit.x, unit.y),
                                delta: (dx, dy),
                                ..Default::default()
                            },
                        );
                        if remote {
                            mounts::update(&world, &NOOP, &unit, command, dt);
                        } else {
                            mounts::update_with(
                                &world,
                                &NOOP,
                                &unit,
                                dt,
                                mounts::Shooter::Local,
                                |_, _| command,
                            );
                        }
                        data.write_s(kind).unwrap();
                        data.write_bool(remote).unwrap();
                        for value in [dt, vx, vy, dx, dy] {
                            data.write_f(value).unwrap();
                        }
                        let arm = extras.weapons.get(&unit.id).unwrap();
                        let mut fired = 0;
                        for m in &arm.mounts {
                            data.write_i(m.shots).unwrap();
                            data.write_f(m.reload).unwrap();
                            fired += m.shots;
                        }
                        if fired != 0 {
                            assert_eq!(fired, i32::from(weapon_mounts(kind)[0].shots));
                            outcomes |= 1 << usize::from(remote);
                        }
                    }
                    counts[outcomes] += 1;
                }
            }
        }
    }
    // Neither, only the AI, only the player, both.
    assert_eq!(counts, [288; 4]);
    save("bullet-shoot-speed.bin", data);
}
