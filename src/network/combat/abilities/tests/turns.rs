//! Exercise fields through a complete frame. Both owner and recipient
//! can cross the boundary while the group cursor is moving.
use super::*;
use crate::network::{simulation::frame, units::spawn_unit_world};

fn ocean() -> DynamicWorld {
    let (mut w, _) = test_world();
    w.core_position = -1;
    for y in 0..40 {
        for x in 0..40 {
            w.floors[y * 40 + x] = if x < 12 || y > 20 { 21 } else { 33 };
        }
    }
    {
        let mut rules = w.wave_rules.write();
        rules.pvp = true;
        rules.waves_enabled = false;
    }
    *w.game_state.simulation_time.write() = 241.;
    w.game_state.extras.destruction.lock().rand.set_seed(1111);
    w
}

fn launch(w: &DynamicWorld, kind: i16, team: u8, pos: (f32, f32), velocity: (f32, f32)) -> i32 {
    let id = spawn_unit_world(w, kind, team, pos.0, pos.1, 0.).unwrap();
    let mut u = w.enemies.get_mut(&id).unwrap();
    (u.velocity_x, u.velocity_y) = velocity;
    if kind == 0 {
        u.health = 100.;
        u.shield = 9.;
    } else {
        let field = &fields(kind)[0];
        u.ability_runtime.get_or_insert_with(Default::default).timer =
            if field.kind == crate::game::abilities::SUPPRESSION {
                field.duration
            } else {
                field.reload
            } - 1.;
    }
    id
}

fn bodies(data: &mut Vec<u8>) {
    for (kind, team) in [(33, 2), (33, 1), (31, 1)] {
        for first in [true, false] {
            for edge in [0., 8.] {
                for vx in [-10., 0., 10.] {
                    for tx in [-10., 0., 10.] {
                        let w = ocean();
                        let x = 64. + fields(kind)[0].range + edge;
                        data.write_s(kind).unwrap();
                        data.write_b(team).unwrap();
                        data.write_bool(first).unwrap();
                        for f in [x, vx, tx] {
                            data.write_f(f).unwrap();
                        }
                        let mut target = 0;
                        let mut owner = 0;
                        for emitter in [first, !first] {
                            if emitter {
                                owner = launch(&w, kind, 1, (64., 128.), (vx, 0.));
                            } else {
                                target = launch(&w, 0, team, (x, 128.), (tx, 0.));
                            }
                        }
                        data.write_i(owner).unwrap();
                        data.write_i(target).unwrap();
                        frame::update(&w, &NOOP, 1.);
                        let sx = w.enemies.get(&owner).unwrap().x;
                        let u = w.enemies.get(&target).unwrap();
                        let duration = |status| {
                            u.statuses
                                .iter()
                                .find(|s| s.effect == status)
                                .map_or(0., |s| s.time)
                        };
                        let distance = x + if first { 0. } else { tx } - sx;
                        let hit = distance < fields(kind)[0].range + 4.;
                        let time = if first { 359. } else { 360. };
                        assert_eq!(sx, 64. + vx);
                        assert_eq!(u.x, x + tx);
                        if hit && team == 2 {
                            assert_eq!((u.health, u.shield, duration(10)), (69., 0., time));
                        } else if hit && kind == 33 {
                            assert_eq!(u.health, 102.25);
                        } else if hit {
                            assert_eq!(duration(14), time);
                        } else {
                            assert_eq!(
                                (u.health, u.shield, duration(10), duration(14)),
                                (100., 9., 0., 0.)
                            );
                        }
                        for f in [sx, u.x, u.health, u.shield, duration(10), duration(14)] {
                            data.write_f(f).unwrap();
                        }
                    }
                }
            }
        }
    }
}

fn buildings(data: &mut Vec<u8>) {
    for (kind, x, y) in [(34, 94., 256.), (52, 83., 256.), (54, 40., 40.)] {
        for vx in [-16., 0., 16.] {
            for dx in [-8., 0., 8.] {
                let w = ocean();
                let pos = super::area::buildings(&w, data, &[(36, 32, 245, 2)])[0];
                data.write_s(kind).unwrap();
                for f in [x + dx, y, vx] {
                    data.write_f(f).unwrap();
                }
                let id = launch(&w, kind, 1, (x + dx, y), (vx, 0.));
                data.write_i(id).unwrap();
                frame::update(&w, &NOOP, 1.);
                data.write_f(w.enemies.get(&id).unwrap().x).unwrap();
                let remaining = w.heal_suppression.get(&pos).map_or(-1., |v| *v);
                let edge = if kind == 54 { 0. } else { 8. };
                assert_eq!(
                    remaining,
                    if dx + vx >= edge {
                        fields(kind)[0].reload + 1.
                    } else {
                        -1.
                    }
                );
                data.write_f(remaining).unwrap();
            }
        }
    }
}

fn duels(data: &mut Vec<u8>) {
    for first in [true, false] {
        for shield in [0., 25., 60.] {
            for hp in [1., 50.] {
                let w = ocean();
                data.write_bool(first).unwrap();
                data.write_f(shield).unwrap();
                data.write_f(hp).unwrap();
                let mut ids = [0; 2];
                for a in [first, !first] {
                    let id = launch(
                        &w,
                        33,
                        if a { 1 } else { 2 },
                        (64., if a { 74. } else { 242. }),
                        (0., 0.),
                    );
                    ids[usize::from(!a)] = id;
                    let mut u = w.enemies.get_mut(&id).unwrap();
                    u.health = hp;
                    u.shield = shield;
                }
                for id in ids {
                    data.write_i(id).unwrap();
                }
                frame::update(&w, &NOOP, 1.);
                let fatal = shield + hp <= 28.;
                for (i, id) in ids.into_iter().enumerate() {
                    let owner = w.enemies.get(&id);
                    let led = first == (i == 0);
                    assert_eq!(owner.is_some(), led || !fatal);
                    data.write_bool(owner.is_some()).unwrap();
                    if let Some(u) = owner {
                        let damage = if fatal { 0. } else { 28. };
                        assert_eq!(u.health, hp - (damage - shield).max(0.));
                        assert_eq!(u.shield, (shield - damage).max(0.));
                        data.write_f(u.health).unwrap();
                        data.write_f(u.shield).unwrap();
                        data.write_f(
                            u.statuses
                                .iter()
                                .find(|s| s.effect == 10)
                                .map_or(0., |s| s.time),
                        )
                        .unwrap();
                    }
                }
            }
        }
    }
}

#[test]
fn area_fields_fire_between_motion_and_the_next_unit_turn() {
    let mut data = Vec::new();
    bodies(&mut data);
    buildings(&mut data);
    duels(&mut data);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("field-turns.bin"), data).unwrap();
    }
}
