//! Keep the weapon disarmed and reset the carrier's position before
//! each pass so it can observe several consecutive acquisition intervals.
use super::*;
use crate::{
    compat_target::SimulationVersion,
    network::{
        combat::{checkpoint::replay::reload_body, tests::insert_wall_at_team},
        units::StatusContainer,
        world::ProjectileHit,
    },
};

const EAST: i32 = (17 << 16) | 16;
const WEST: i32 = (15 << 16) | 16;

#[test]
fn missile_scans_follow_the_visible_clock_after_replacement_and_reload() {
    for profile in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut trace = Vec::new();
        let mut ticks = 0;
        let mut locks = 0;
        let mut turns = 0;
        for bullet in [92, 104, 106, 186, 189, 192, 194] {
            for mode in 0..9u8 {
                // Leave both belts alone, rebuild them, or change their
                // team for a turn without destroying either object.
                for edit in 0..3 {
                    let (mut world, _) = test_world();
                    world.floors.fill(33);
                    world.core_position = -1;
                    world.game_state.simulation_version = profile;
                    let start = if mode == 6 { 1_048_575. } else { 240. };
                    *world.game_state.simulation_time.write() = start;
                    let owner = spawn_unit_world(&world, 45, 1, 64., 64., 0.).unwrap();
                    let id =
                        spawn_launcher_unit(&world, bullet, 1, Some(owner), None, 128., 128., 0.)
                            .unwrap();
                    world
                        .enemies
                        .get_mut(&id)
                        .unwrap()
                        .apply_status(crate::game::status::STATUS_DISARMED, 100.);
                    trace.write_s(bullet).unwrap();
                    trace.write_b(mode).unwrap();
                    trace.write_i(id).unwrap();
                    trace.write_b(edit).unwrap();
                    trace.write_f(start).unwrap();
                    let mut previous = -1;
                    let mut generation = 0;
                    for step in 1..=32 {
                        if step == 1 || edit == 1 && matches!(step, 2 | 11 | 21) {
                            generation += 1;
                            for pos in [WEST, EAST] {
                                insert_wall_at_team(&world, pos, 257, 2, 45.);
                                world.tiles.get_mut(&pos).unwrap().generation = generation;
                            }
                        }
                        if edit == 2 && matches!(step, 2 | 3 | 11 | 12 | 21 | 22) {
                            let team = if matches!(step, 2 | 11 | 21) { 1 } else { 2 };
                            for pos in [WEST, EAST] {
                                world.tiles.get_mut(&pos).unwrap().team = team;
                            }
                        }
                        if matches!(step, 3 | 12 | 18 | 25) {
                            reload_body(&world, id);
                        }
                        let dt = match (mode, step % 2) {
                            (0 | 8, _) => 1.,
                            (1 | 6, _) => 0.8,
                            (2, _) => 0.4,
                            (3, _) => 0.1,
                            (4, 0) => 1.35,
                            (4, _) => 0.25,
                            (5, 0) => 1.1,
                            (5, _) => 0.9,
                            (_, 0) => 1.5,
                            _ => 0.5,
                        };
                        let aim = [120., 136., 120., 136., 240.][step % 5];
                        world.weapon_aims.insert((false, owner), (aim, 128.));
                        {
                            let mut missile = world.enemies.get_mut(&id).unwrap();
                            missile.x = 128.;
                            missile.y = 128.;
                            missile.velocity_x = 0.;
                            missile.velocity_y = 0.;
                        }
                        if mode == 8 && step == 12 {
                            *world.game_state.simulation_time.write() = 0.;
                        }
                        world.game_state.simulation_time.advance(dt);
                        assert!(simulate_missile_units(&world, &NOOP, dt));
                        let missile = world.enemies.get(&id).expect("carrier disarmed");
                        let selected = missile.missile_target.map_or(-1, |lock| {
                            let ProjectileHit::Building(pos) = lock.hit else {
                                panic!("unexpected target")
                            };
                            assert_eq!(lock.generation, generation);
                            pos
                        });
                        ticks += 1;
                        locks += usize::from(selected != -1);
                        turns += usize::from(selected != previous);
                        previous = selected;
                        trace.write_f(dt).unwrap();
                        trace.write_f(aim).unwrap();
                        trace
                            .write_f(*world.game_state.simulation_time.read())
                            .unwrap();
                        trace.write_i(selected).unwrap();
                    }
                }
            }
        }
        assert_eq!((ticks, locks, turns), (6048, 4354, 1274), "{profile:?}");
        if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("mscan-{}.bin", profile.name())),
                trace,
            )
            .unwrap();
        }
    }
}
