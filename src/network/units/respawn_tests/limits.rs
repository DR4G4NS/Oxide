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
        assert_eq!(live.active_unit_ids().len(), before);
        data.write_i(before as i32).unwrap();
        assert_eq!(changed, limits::drain_cap_deaths(&live, &out));
        assert!(!limits::drain_cap_deaths(&live, &out));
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
fn legacy_add_keeps_the_entity_readable_until_the_posted_turn() {
    let root = std::env::var_os("OXIDE_LIMIT_FIXTURES").map(PathBuf::from);
    let mut data = Vec::new();
    for label in [
        "v4",
        "v5",
        "v6",
        "v7",
        "v8",
        "v9",
        "v10",
        "v11",
        "v5-archipelago-poly",
    ] {
        let bytes = fs::read(format!("tests/fixtures/msav-world-entities/{label}.msav")).unwrap();
        let w = load_msav_world(&bytes, label).unwrap();
        let excess = limits::native_caps(&w, &NOOP);
        assert_eq!(excess, label != "v5-archipelago-poly", "{label}");
        let ids = w.active_unit_ids();
        assert_eq!(ids.len(), 1);
        {
            let u = w.enemies.get(&ids[0]).unwrap();
            data.write_b(u.entity_class).unwrap();
            data.write_s(u.unit_type).unwrap();
            data.write_b(u.team).unwrap();
            data.write_f(u.health).unwrap();
            data.write_bool(u.spawned_by_core).unwrap();
            data.write_bool(excess).unwrap();
        }
        assert_eq!(
            *w.game_state.extras.pending_cap_deaths.lock(),
            if excess { ids } else { vec![] }
        );
        assert_eq!(limits::drain_cap_deaths(&w, &NOOP), excess);
        assert_eq!(w.active_unit_ids().len(), usize::from(!excess));
        if let Some(dir) = &root {
            fs::write(dir.join(format!("legacy-{label}.msav")), bytes).unwrap();
        }
    }
    if let Some(dir) = root {
        fs::write(dir.join("legacy.bin"), data).unwrap();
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
                    {
                        let mut r = w.wave_rules.write();
                        r.env = env;
                        // Match CheckUnitLimits. Killing a Latum creates five Renales.
                        r.unit_cap = 100;
                    }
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
                    let shots = w.projectiles.len();
                    assert_eq!(
                        out.2.get(),
                        0,
                        "environment death shots are predicted locally"
                    );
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

#[test]
fn team_caps_follow_avatars_and_nested_passengers_until_impact() {
    use crate::network::{
        combat::advance_destruction,
        economy::{can_create_unit, team_unit_count},
        units::carried_body,
        world::CarriedPayload,
    };
    let mut w = authority_world();
    w.floors.fill(33);
    {
        let mut r = w.wave_rules.write();
        r.env = 1;
        r.unit_cap = 100;
        r.unit_cap_variable = false;
        r.unit_crash_damage_multiplier = 0.;
        r.damage_explosions = false;
    }
    for (index, kind) in [35, 36, 37, 58, 59, 60].into_iter().enumerate() {
        let team = if index % 2 == 0 { 1 } else { 5 };
        let x = 40. + 40. * index as f32;
        let regular = spawn_unit_world(&w, kind, team, x, 40., 90.).unwrap();
        // A player waiting, absent or driving something else does not
        // contribute another copy of the ship kept in the profile.
        for state in 0..5 {
            let mut p = session(10 * index as i32 + 200 + state);
            p.x = x;
            p.y = 80.;
            p.building = false;
            p.controlled_unit = match state {
                1 => ControlledUnit::Standard(regular),
                2 => ControlledUnit::Building(SITE),
                _ => ControlledUnit::Core,
            };
            register_pilot(&w, &p, team, kind);
            let mut combat = w.players.get_mut(&p.unit_id).unwrap();
            combat.x = x;
            combat.y = 80.;
            combat.dead = state == 3;
            combat.health = if combat.dead {
                0.
            } else {
                crate::game::unit_types::unit_stats(kind).unwrap().health
            };
            if kind >= 58 && state == 0 {
                combat
                    .payloads
                    .push(CarriedPayload::Unit(carried_body(&w, 0, team).unwrap()));
            }
            drop(combat);
            if state != 4 {
                w.player_sessions.insert(p.unit_id, p);
            }
        }
        assert_eq!(team_unit_count(&w, team, kind), 2);
    }
    assert_eq!(team_unit_count(&w, 1, 0), 1);
    assert_eq!(team_unit_count(&w, 5, 0), 2);
    let oct = spawn_unit_world(&w, 24, 1, 160., 232., 90.).unwrap();
    let mut inner = carried_body(&w, 22, 1).unwrap();
    inner
        .payloads
        .push(CarriedPayload::Unit(carried_body(&w, 15, 1).unwrap()));
    w.enemies
        .get_mut(&oct)
        .unwrap()
        .payloads
        .push(CarriedPayload::Unit(inner));
    let msav = save_msav_world(&w).unwrap();
    let mut data = Vec::new();
    data.write_i(oct).unwrap();
    for i in 0..8 {
        let cap = i % 4;
        let mut rules = w.wave_rules.write();
        rules.unit_cap = cap;
        rules.pvp = i >= 4;
        rules.unit_whitelist = i == 3 || i == 7;
        rules.banned_units = if i % 2 == 0 {
            vec![]
        } else {
            vec![0, 15, 37, 59, 63]
        };
        drop(rules);
        for team in [1, 2, 5, 6] {
            for kind in 0..70 {
                data.write_i(team_unit_count(&w, team, kind) as i32)
                    .unwrap();
                data.write_bool(can_create_unit(&w, team, kind)).unwrap();
            }
        }
    }
    {
        let mut rules = w.wave_rules.write();
        rules.default_team = 5;
        rules.wave_team = 1;
        rules.unit_cap = 1;
        rules.unit_whitelist = false;
        rules.banned_units.clear();
    }
    kill_enemy(&w, &NOOP, oct);
    let mut held = 0;
    for tick in 0..=80 {
        if tick > 0 {
            advance_destruction(&w, &NOOP, 1.);
        }
        let hostiles = w.game_state.enemies_count.load(Ordering::Relaxed);
        let destroyed = w.game_state.game_stats.read().enemy_units_destroyed;
        assert_eq!(
            (hostiles, destroyed),
            if tick < 56 { (1, 0) } else { (0, 1) }
        );
        data.write_i(hostiles as i32).unwrap();
        data.write_i(destroyed as i32).unwrap();
        for kind in [24, 22, 15] {
            let count = team_unit_count(&w, 1, kind);
            let allowed = can_create_unit(&w, 1, kind);
            data.write_i(count as i32).unwrap();
            data.write_bool(allowed).unwrap();
            assert_eq!(count, usize::from(tick < 56), "tick={tick} kind={kind}");
            assert_eq!(allowed, count == 0);
            held += count;
        }
    }
    assert_eq!(held, 168);
    if let Some(dir) = std::env::var_os("OXIDE_LIMIT_FIXTURES") {
        let dir = PathBuf::from(dir);
        fs::write(dir.join("crew.msav"), msav).unwrap();
        fs::write(dir.join("crew.bin"), data).unwrap();
    }
}

mod live;
