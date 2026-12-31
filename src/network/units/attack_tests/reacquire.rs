//! A target can be lost without being destroyed. Compare both command
//! and wave controllers as a carrier unloads, changes teams or is replaced.
use super::*;
use crate::network::combat::aim::command::wave;
use crate::{network::world::ProjectileHit, state::weapons::Lock};

fn key(lock: Option<Lock>) -> i32 {
    lock.map_or(-1, |l| match l.hit {
        ProjectileHit::Unit(id) => id,
        other => panic!("unexpected target {other:?}"),
    })
}

#[test]
fn command_search_intervals_distinguish_unloaded_allied_and_removed_targets() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut totals = [[0usize; 7]; 4];
        for kind in [0, 5, 15, 16, 30, 45, 52, 54] {
            let weapons: Vec<_> = weapon_mounts(kind)
                .iter()
                .filter(|w| mounts::controlled(w) && w.ai_controllable && !w.no_attack)
                .collect();
            for target in 58..=60 {
                for scene in 0..32 {
                    let enemy = (8..16).contains(&scene);
                    let explicit = scene >= 16;
                    let alternate = scene >= 24;
                    let counts = &mut totals[usize::from(scene / 8)];
                    let edit = scene % 8;
                    let mut world = authority_world();
                    world.game_state.simulation_version = version;
                    let floor = if unit_stats(kind).unwrap().water_move {
                        22
                    } else {
                        33
                    };
                    world.core_position = -1;
                    world.width = 112;
                    world.height = 112;
                    world.floors = vec![floor; 112 * 112];
                    world.base_blocks = vec![0; 112 * 112];
                    world.overlays = vec![0; 112 * 112];
                    world.base_centers = vec![false; 112 * 112];
                    world.wave_rules.write().waves_enabled = enemy;
                    let team = if enemy { 2 } else { 1 };
                    let id = spawn_unit_world(&world, kind, team, 248., 425., 137.).unwrap();
                    if enemy {
                        let mut arm = world.game_state.extras.weapons.get_mut(&id).unwrap();
                        // Hold every barrel on reload to isolate the AI's requests.
                        for m in &mut arm.mounts {
                            m.reload = 1_000_000.;
                        }
                    } else {
                        let mut order = fresh_command_order(id, 0);
                        order.stances = 1 << 1;
                        world.unit_orders.insert(id, order);
                    }
                    let spawn =
                        || spawn_unit_world(&world, target, 3 - team, 291., 418., 0.).unwrap();
                    let mut victim = spawn();
                    let mut second = -1;
                    if explicit {
                        let mut order = world.unit_orders.get_mut(&id).unwrap();
                        order.target_kind = 2;
                        order.target_id = victim;
                        order.target_x = Some(291.);
                        order.target_y = Some(418.);
                    }
                    data.write_s(kind).unwrap();
                    data.write_i(id).unwrap();
                    data.write_s(floor).unwrap();
                    data.write_s(target).unwrap();
                    data.write_b(scene).unwrap();
                    data.write_s(weapons.len() as i16).unwrap();
                    for w in &weapons {
                        data.write_b(w.index).unwrap();
                    }
                    counts[0] += 1;
                    *world.game_state.simulation_time.write() = 1000.;
                    for step in 1..=if enemy { 128 } else { 66 } {
                        let dt = if edit >= 5 { 0.8 } else { 1. };
                        let edge = if edit >= 5 { 14 } else { 11 };
                        if alternate && step == edge {
                            second =
                                spawn_unit_world(&world, 15, 3 - team, 277., 420., 0.).unwrap();
                        }
                        let loaded = if alternate {
                            match edit {
                                1 | 5 => step != edge,
                                2 | 6 => step < edge,
                                _ => true,
                            }
                        } else {
                            match edit {
                                1 | 5 => step != 2,
                                2 => !(11..40).contains(&step),
                                6 => !matches!(step, 9 | 22 | 45 | 55),
                                _ => true,
                            }
                        };
                        let friend = edit == 3
                            && if alternate {
                                step == edge
                            } else {
                                matches!(step, 9 | 23 | 45)
                            };
                        let remove = if alternate {
                            step == edge
                        } else {
                            matches!(step, 10 | 36)
                        };
                        if matches!(edit, 4 | 7) && remove {
                            world.enemies.remove(&victim);
                            world.unregister_unit_group(victim);
                            victim = spawn();
                        }
                        {
                            let mut ship = world.enemies.get_mut(&victim).unwrap();
                            ship.team = if friend { team } else { 3 - team };
                            ship.payloads.clear();
                            if loaded {
                                let team = ship.team;
                                ship.payloads
                                    .push(crate::network::world::CarriedPayload::test_wall(team));
                            }
                        }
                        if matches!(step, 2 | 11 | 24) {
                            crate::network::combat::checkpoint::replay::interrupt(&world);
                        }
                        world.game_state.simulation_time.advance(dt);
                        world
                            .game_state
                            .world_ticks
                            .store(step as u64, Ordering::Relaxed);
                        if enemy {
                            let mut actor = world.enemies.get_mut(&id).unwrap();
                            actor.x = 248.;
                            actor.y = 425.;
                            actor.velocity_x = 0.;
                            actor.velocity_y = 0.;
                            actor.rotation = 137.;
                        }
                        collision::sample_motion(&world, dt);
                        let snap = world.enemies.get(&id).unwrap().clone();
                        if enemy {
                            let mut lanes = wave::Lanes::new(&world);
                            wave::drive(&world, &NOOP, &mut lanes, snap, dt);
                        } else {
                            unit_orders::drive_order(&world, &NOOP, &snap, dt);
                        }
                        data.write_i(victim).unwrap();
                        data.write_bool(loaded).unwrap();
                        data.write_bool(friend).unwrap();
                        data.write_f(dt).unwrap();
                        if alternate {
                            data.write_i(second).unwrap();
                        }
                        if explicit {
                            data.write_i(world.unit_orders.get(&id).unwrap().target_id)
                                .unwrap();
                        }
                        let arm = world.game_state.extras.weapons.get(&id).unwrap();
                        let main = key(arm.tracking.main);
                        data.write_i(main).unwrap();
                        data.write_f(arm.tracking.scan_time).unwrap();
                        counts[1] += 1;
                        counts[2] += usize::from(main != -1);
                        counts[3] += usize::from(
                            arm.tracking.scan_time == *world.game_state.simulation_time.read(),
                        );
                        for w in &weapons {
                            let mount = &arm.mounts[w.index as usize];
                            assert!(enemy || !mount.command.shoot);
                            data.write_i(key(mount.lock)).unwrap();
                            data.write_bool(mount.command.rotate).unwrap();
                            data.write_bool(mount.command.shoot).unwrap();
                            counts[6] += usize::from(mount.command.shoot);
                            counts[4] += usize::from(mount.lock.is_some());
                            counts[5] += usize::from(mount.command.rotate);
                        }
                    }
                }
            }
        }
        // Scenes, turns, main locks, searches without a timer reset,
        // mount locks, rotation requests and trigger requests.
        assert_eq!(
            totals,
            [
                [192, 12672, 4965, 726, 8937, 8937, 0],
                [192, 24576, 10605, 561, 19089, 19089, 19089],
                [192, 12672, 5055, 801, 9153, 8531, 0],
                [192, 12672, 6345, 840, 11421, 10601, 0],
            ],
            "{version:?}"
        );
        if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("reacquire-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}
