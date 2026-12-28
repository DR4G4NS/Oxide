use super::*;
use crate::{
    engine::msav_roundtrip::{load_msav_world, save_msav_world},
    network::{
        buildings::block_footprint,
        combat::limits,
        economy::team_unit_cap,
        protocol::{UNIT_CAP_DEATH_PACKET_ID, UNIT_DESTROY_PACKET_ID, UNIT_ENV_DEATH_PACKET_ID},
        simulation::simulate_all_unit_statuses,
    },
};
use std::{fs, path::PathBuf};

#[derive(Default)]
struct Deaths(
    RefCell<Vec<u8>>,
    std::cell::Cell<usize>,
    std::cell::Cell<usize>,
);
impl FrameEmit for Deaths {
    fn broadcast(&self, frame: Vec<u8>) {
        let packet = read_packet(&frame[2..]).unwrap();
        if packet[0] == crate::network::protocol::CREATE_BULLET_PACKET_ID {
            self.2.set(self.2.get() + 1);
            return;
        }
        if matches!(
            packet[0],
            UNIT_CAP_DEATH_PACKET_ID | UNIT_ENV_DEATH_PACKET_ID
        ) {
            self.1.set(self.1.get() + 1);
        }
        assert!(
            matches!(
                packet[0],
                UNIT_CAP_DEATH_PACKET_ID | UNIT_DESTROY_PACKET_ID | UNIT_ENV_DEATH_PACKET_ID
            ),
            "unexpected RPC {}",
            packet[0]
        );
        self.0.borrow_mut().extend(packet);
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

impl Deaths {
    fn write(self, data: &mut Vec<u8>) -> usize {
        let bytes = self.0.into_inner();
        let killed = self.1.get();
        data.write_i(bytes.len() as i32).unwrap();
        data.extend(bytes);
        killed
    }
}

#[test]
fn native_caps_apply_at_add_in_original_order_and_leave_old_formations_intact() {
    let root = std::env::var_os("OXIDE_LIMIT_FIXTURES").map(PathBuf::from);
    let mut data = Vec::new();
    let mut total = 0;
    for scenario in 0..12 {
        let mut w = authority_world();
        w.floors.fill(33);
        {
            let mut r = w.wave_rules.write();
            r.env = 1;
            r.unit_cap = match scenario {
                0 | 7..=9 => 0,
                2 => 3,
                3 => -2,
                10 => -4,
                11 => 7,
                _ => 1,
            };
            r.unit_cap_variable = matches!(scenario, 7..=10);
            r.disable_unit_cap = scenario == 4;
            r.editor = scenario == 5;
            r.pvp = scenario == 6 || scenario == 11;
            r.unit_crash_damage_multiplier = 0.;
            r.damage_explosions = false;
            r.wave_team = if scenario == 9 { 5 } else { 2 };
        }
        let block = match scenario {
            7 => 339,
            8 => 343,
            9 => 341,
            10 => 340,
            _ => 0,
        };
        if block > 0 {
            core(&w, 1, MAIN, block);
            w.tiles.insert(
                MAIN,
                DynamicTile {
                    position: MAIN,
                    block,
                    team: 1,
                    health: crate::game::content::block_health(block),
                    occupied: block_footprint(&w, MAIN, block).unwrap(),
                    ..Default::default()
                },
            );
        }
        let teams = [1, 2, 5, 6, 255];
        for n in 0..27 {
            for &team in &teams {
                if n >= 5 && team != 1 {
                    continue;
                }
                let x = if team == 255 {
                    280.
                } else {
                    100. + 24. * f32::from(team)
                };
                for kind in [0, 15, 35] {
                    let id =
                        spawn_unit_world(&w, kind, team, x, 128. + 12. * f32::from(kind % 3), 0.)
                            .unwrap();
                    if kind == 35 && n == 1 {
                        w.enemies.get_mut(&id).unwrap().spawned_by_core = true;
                    }
                }
            }
        }
        let bytes = save_msav_world(&w).unwrap();
        let live = load_msav_world(&bytes, "cap").unwrap();
        let before = live.active_unit_ids().len();
        assert_eq!(before, 141);
        for &team in &teams {
            let cap = team_unit_cap(&live, team);
            assert_eq!(
                cap,
                team_unit_cap(&w, team),
                "scenario {scenario} team {team}"
            );
            data.write_i(cap).unwrap();
        }
        let out = Deaths::default();
        let changed = limits::native_caps(&live, &out);
        let killed = out.write(&mut data);
        let after = live.active_unit_ids();
        assert_eq!(before, after.len() + killed);
        assert_eq!(changed, killed != 0);
        assert_eq!(killed == 0, matches!(scenario, 4 | 5));
        total += killed;
        data.write_i(live.game_state.game_stats.read().enemy_units_destroyed as i32)
            .unwrap();
        data.write_s(after.len() as i16).unwrap();
        for &id in &after {
            data.write_i(id).unwrap();
        }
        if let Some(dir) = &root {
            fs::write(dir.join(format!("cap-{scenario}.msav")), bytes).unwrap();
        }
        if scenario == 4 {
            // Updating the rules doesn't run Unit.add again.
            {
                let mut rules = live.wave_rules.write();
                rules.disable_unit_cap = false;
                rules.unit_cap = 0;
            }
            let ordinary = after
                .iter()
                .filter(|id| !live.enemies.get(*id).unwrap().spawned_by_core)
                .copied()
                .collect::<Vec<_>>();
            simulate_all_unit_statuses(&live, &NOOP, 1.);
            assert!(ordinary.iter().all(|id| live.enemies.contains_key(id)));
        }
    }
    assert_eq!(total, 828);
    if let Some(dir) = root {
        fs::write(dir.join("caps.bin"), data).unwrap();
    }
}

#[test]
fn environment_deaths_retire_units_and_core_avatars_without_delayed_wrecks() {
    let mut data = Vec::new();
    let mut total = 0;
    for kind in [
        0, 1, 2, 5, 10, 15, 20, 24, 25, 30, 35, 36, 37, 38, 40, 43, 45, 49, 52, 54, 56, 57, 58, 59,
        60,
    ] {
        for pilot in [false, true] {
            if pilot && !matches!(kind, 35..=37 | 58..=60) {
                continue;
            }
            for moving in [false, true] {
                for env in [0, 1, 2, 16, 17, 32, 64, 128, 233, -1] {
                    let mut w = authority_world();
                    w.floors.fill(if matches!(kind, 25 | 30) { 21 } else { 33 });
                    w.wave_rules.write().env = env;
                    let id = if pilot {
                        let mut p = session(1);
                        p.x = 160.;
                        p.y = 160.;
                        register_pilot(&w, &p, 1, kind);
                        let id = p.unit_id;
                        {
                            let mut state = w.players.get_mut(&id).unwrap();
                            state.x = p.x;
                            state.y = p.y;
                            state.health =
                                crate::game::unit_types::unit_stats(kind).unwrap().health;
                        }
                        w.player_sessions.insert(id, p);
                        id
                    } else {
                        spawn_unit_world(&w, kind, 1, 160., 160., 90.).unwrap()
                    };
                    if moving {
                        if pilot {
                            w.players.get_mut(&id).unwrap().x = 128.;
                        } else {
                            w.enemies.get_mut(&id).unwrap().x = 128.;
                        }
                        crate::network::units::collision::sample_motion(&w, 1.);
                        if pilot {
                            w.players.get_mut(&id).unwrap().x = 160.;
                        } else {
                            w.enemies.get_mut(&id).unwrap().x = 160.;
                        }
                    }
                    crate::network::units::collision::sample_motion(&w, 1.);
                    let out = Deaths::default();
                    w.game_state.extras.destruction.lock().rand.set_seed(471);
                    simulate_all_unit_statuses(&w, &out, 1.);
                    data.write_s(kind).unwrap();
                    data.write_bool(pilot).unwrap();
                    data.write_bool(moving).unwrap();
                    data.write_i(env).unwrap();
                    data.write_i(id).unwrap();
                    let shots = out.2.get();
                    let removed = out.write(&mut data);
                    assert_eq!(
                        removed,
                        usize::from(!crate::game::unit_types::unit_supports_env(kind, env))
                    );
                    total += removed;
                    if pilot {
                        let state = w.players.get(&id).unwrap();
                        assert_eq!(state.dead, removed == 1);
                        if state.dead {
                            assert_eq!(state.respawn_timer, 60.);
                        }
                    } else {
                        assert_eq!(w.enemies.contains_key(&id), removed == 0);
                    }
                    data.write_i(w.game_state.game_stats.read().enemy_units_destroyed as i32)
                        .unwrap();
                    data.write_s(shots as i16).unwrap();
                    data.write_s((w.enemies.len() + usize::from(pilot && removed == 0)) as i16)
                        .unwrap();
                    data.write_s(w.puddles.puddles.len() as i16).unwrap();
                    if removed != 0 {
                        data.write_f(
                            w.game_state
                                .extras
                                .destruction
                                .lock()
                                .rand
                                .clone()
                                .next_float(),
                        )
                        .unwrap();
                    }
                }
            }
        }
    }
    assert_eq!(total, 408);
    if let Some(dir) = std::env::var_os("OXIDE_LIMIT_FIXTURES") {
        fs::write(PathBuf::from(dir).join("environment.bin"), data).unwrap();
    }
}
