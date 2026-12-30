//! Evoke, Incite and Emanate are only targetable with a payload.
//! Hold the missile in acquisition range and vary the order of unloading,
//! the four-tick target search and the end of a temporary disarm.
use super::*;
use crate::{
    compat_target::SimulationVersion,
    network::{
        combat::{
            checkpoint::replay::reload_body, projectiles::simulate_projectiles,
            tests::insert_wall_at_team,
        },
        units::StatusContainer,
        world::{CarriedBuildPayload, CarriedPayload, ProjectileHit},
    },
};

#[test]
fn builder_payload_changes_cancel_missile_locks_before_the_next_scan() {
    for profile in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut trace = Vec::new();
        let mut counts = [0usize; 6];
        for kind in 58..=60 {
            for bullet in [92, 104, 106, 186, 189, 192, 194] {
                for mode in 0..8 {
                    let (mut w, _) = test_world();
                    w.core_position = -1;
                    w.floors.fill(33);
                    w.game_state.simulation_version = profile;
                    *w.game_state.simulation_time.write() = 240.;
                    let builder = spawn_unit_world(&w, kind, 2, 130., 128., 0.).unwrap();
                    let pos = (1 << 16) | 1;
                    insert_wall_at_team(&w, pos, 257, 2, 45.);
                    let cargo = CarriedPayload::Build(CarriedBuildPayload {
                        tile: w.tiles.remove(&pos).unwrap().1,
                        version: 0,
                        sync: Vec::new(),
                    });
                    {
                        let mut body = w.enemies.get_mut(&builder).unwrap();
                        body.health = 1000.;
                        body.shield = 9.;
                    }
                    w.game_state.extras.destruction.lock().rand.set_seed(1111);
                    let id =
                        spawn_launcher_unit(&w, bullet, 1, None, None, 128., 128., 0.).unwrap();
                    let armed = [99, 99, 2, 3, 5, 4, 2, 6][mode];
                    w.enemies
                        .get_mut(&id)
                        .unwrap()
                        .apply_status(crate::game::status::STATUS_DISARMED, 100.);
                    trace.write_s(kind).unwrap();
                    trace.write_s(bullet).unwrap();
                    trace.write_i(builder).unwrap();
                    trace.write_i(id).unwrap();
                    trace.write_b(armed).unwrap();
                    counts[0] += 1;
                    for tick in 1..=24 {
                        let dt = if mode % 2 == 0 { 1. } else { 0.8 };
                        let loaded = match mode {
                            0 | 1 => !matches!(tick, 2 | 6 | 11..=12 | 21),
                            2 => true,
                            3 => tick > 1,
                            4 => false,
                            5 => tick != 2,
                            6 => tick == 1,
                            _ => !matches!(tick,2..=3 | 6..=7),
                        };
                        {
                            let mut body = w.enemies.get_mut(&builder).unwrap();
                            body.payloads.clear();
                            if loaded {
                                body.payloads.push(cargo.clone());
                            }
                        }
                        if matches!(tick, 2 | 8 | 15) {
                            reload_body(&w, id);
                        }
                        {
                            let mut m = w.enemies.get_mut(&id).unwrap();
                            m.x = 128.;
                            m.y = 128.;
                            m.velocity_x = 0.;
                            m.velocity_y = 0.;
                            if tick == armed {
                                m.clear_statuses();
                            }
                        }
                        w.game_state.simulation_time.advance(dt);
                        simulate_missile_units(&w, &NOOP, dt);
                        simulate_projectiles(&w, &NOOP, dt);
                        let alive = w.enemies.contains_key(&id);
                        let lock = w.enemies.get(&id).and_then(|m| m.missile_target);
                        if let Some(l) = lock {
                            assert!(loaded);
                            assert_eq!(l.hit, ProjectileHit::Unit(builder));
                        }
                        if !alive {
                            assert!(loaded, "empty carrier {kind} hit by {bullet} at {tick}");
                        }
                        let body = w.enemies.get(&builder).unwrap();
                        counts[1] += 1;
                        counts[2] += usize::from(loaded);
                        counts[3] += usize::from(lock.is_some());
                        counts[4] += usize::from(!alive);
                        counts[5] += usize::from(body.health < 1000.);
                        trace.write_f(dt).unwrap();
                        trace.write_bool(loaded).unwrap();
                        trace.write_bool(alive).unwrap();
                        trace.write_bool(lock.is_some()).unwrap();
                        trace.write_f(body.health).unwrap();
                        trace.write_f(body.shield).unwrap();
                        if !alive {
                            break;
                        }
                    }
                }
            }
        }
        assert_eq!(counts, [168, 3819, 2496, 75, 12, 12], "{profile:?}");
        if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("builder-lock-{}.bin", profile.name())),
                trace,
            )
            .unwrap();
        }
    }
}
