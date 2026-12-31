//! Two launches straddle a moving target in the live group. The order of
//! the hit, the swap on removal and the target's turn all matter.
use super::*;

#[test]
fn missiles_cross_a_moving_target_in_live_group_order() {
    use crate::compat_target::SimulationVersion;
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = vec![];
        for bullet in [92, 104, 106, 186, 189, 192, 194] {
            for forward in [true, false] {
                for slot in 0..3 {
                    let (mut w, _) = test_world();
                    w.core_position = -1;
                    w.floors.fill(33);
                    w.game_state.simulation_version = version;
                    {
                        let mut rules = w.wave_rules.write();
                        rules.pvp = true;
                        rules.waves_enabled = false;
                    }
                    *w.game_state.simulation_time.write() = 241.;
                    w.game_state.extras.destruction.lock().rand.set_seed(1111);
                    data.write_s(bullet).unwrap();
                    data.write_bool(forward).unwrap();
                    data.write_b(slot).unwrap();
                    let mut target = 0;
                    let mut missiles = vec![];
                    for i in 0..3 {
                        let id = if i == slot {
                            let id = spawn_unit_world(
                                &w,
                                0,
                                2,
                                if forward { 136. } else { 146. },
                                128.,
                                0.,
                            )
                            .unwrap();
                            let mut u = w.enemies.get_mut(&id).unwrap();
                            u.velocity_x = if forward { 10. } else { -10. };
                            u.health = 100_000.;
                            u.shield = 9.;
                            target = id;
                            id
                        } else {
                            let id = spawn_launcher_unit(&w, bullet, 1, None, None, 128., 128., 0.)
                                .unwrap();
                            missiles.push(id);
                            id
                        };
                        data.write_i(id).unwrap();
                    }
                    crate::network::simulation::frame::update(&w, &NOOP, 1.);
                    // When the first shot kills itself, the last member
                    // immediately takes its place ahead of the middle one.
                    let expected = match (forward, slot) {
                        (true, 0) | (false, 2) => [true, true],
                        (true, 2) => [false, true],
                        (false, 1) => [true, false],
                        _ => [false, false],
                    };
                    for (&id, live) in missiles.iter().zip(expected) {
                        assert_eq!(
                            w.enemies.contains_key(&id),
                            live,
                            "bullet={bullet} outgoing={forward} slot={slot} id={id}"
                        );
                        data.write_bool(live).unwrap();
                    }
                    let u = w.enemies.get(&target).unwrap();
                    for value in [u.x, u.y, u.health, u.shield] {
                        data.write_f(value).unwrap();
                    }
                    drop(u);
                    data.write_s(
                        w.enemies
                            .iter()
                            .filter(|u| u.unit_type == 68 && !missiles.contains(&u.id))
                            .count() as i16,
                    )
                    .unwrap();
                }
            }
        }
        if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("missile-turns-{}.bin", version.name())),
                &data,
            )
            .unwrap();
        }
    }
}
