//! Check per-team work that runs between the global clock and entity updates.
mod core_clock;
mod editor;
mod hostile_clock;
mod occupation;
mod rounds;
mod timing;
use super::{authority_tests::authority_world, wave_tests::place, *};
use crate::{
    engine::typeio::TeamBlockPlan,
    network::{
        buildings::construction::add_team_plan,
        codec::{read_packet, Writes},
        economy::{items_for_team, items_for_team_mut},
        outbound::FrameEmit,
        protocol::UNIT_SPAWN_PACKET_ID,
        simulation::teams,
    },
};

#[derive(Default)]
struct SpawnPackets(std::cell::RefCell<Vec<Vec<u8>>>);
impl FrameEmit for SpawnPackets {
    fn broadcast(&self, frame: Vec<u8>) {
        let body = read_packet(&frame[2..]).unwrap();
        assert_eq!(body[0], UNIT_SPAWN_PACKET_ID);
        self.0.borrow_mut().push(body[1..].to_vec());
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

const WEST: i32 = (9 << 16) | 20;
const EAST: i32 = (30 << 16) | 15;

#[test]
fn team_core_rules_refill_respawn_and_respect_pvp_and_editor() {
    let mut trace = Vec::new();
    let mut spawns = 0;
    let mut ticks = 0;
    for main in 339..=344 {
        for mode in 0..=13 {
            let world = authority_world();
            let team = if mode == 5 { 1 } else { 2 };
            let planet = (main + mode) % 3;
            let seed = 4123 * main + mode;
            let steps = if mode >= 6 { 1470 } else { 42 };
            let editor = mode == 4;
            let pvp = mode == 3 || mode == 9;
            let incinerate = (main + mode) % 2 == 0;
            let rule = TeamRule {
                fill_items: mode <= 5 || mode == 12,
                prebuild_ai: matches!(mode, 2..=5 | 7 | 9 | 11 | 13),
                build_ai: matches!(mode, 3 | 4 | 6..=10 | 12 | 13),
                rts_ai: mode >= 10,
                ai_core_spawn: mode != 8,
                ..Default::default()
            };
            {
                let mut rules = world.wave_rules.write();
                rules.waves_enabled = false;
                rules.attack_mode = true;
                rules.editor = editor;
                rules.pvp = pvp;
                rules.core_incinerates = incinerate;
                rules.planet = ["serpulo", "erekir", "sun"][planet as usize].into();
                rules.team_rules.insert(team, rule.clone());
            }
            trace.write_i(mode).unwrap();
            trace.write_s(main as i16).unwrap();
            trace.write_i(steps).unwrap();
            trace.write_i(seed).unwrap();
            trace.write_bool(editor).unwrap();
            trace.write_bool(pvp).unwrap();
            trace.write_bool(incinerate).unwrap();
            trace.write_b(planet as u8).unwrap();
            trace.write_b(team).unwrap();
            for b in [
                rule.fill_items,
                rule.ai_core_spawn,
                rule.build_ai,
                rule.prebuild_ai,
                rule.rts_ai,
            ] {
                trace.write_bool(b).unwrap();
            }
            let second = if mode % 2 == 0 {
                main
            } else {
                339 + (main - 338) % 6
            };
            for (pos, block) in [(WEST, main), (EAST, second)] {
                place(&world, pos, block as i16, team);
                trace.write_i(pos).unwrap();
                trace.write_s(block as i16).unwrap();
            }
            add_team_plan(
                &world,
                team,
                TeamBlockPlan {
                    x: 30,
                    y: 30,
                    block: 217,
                    rotation: 0,
                    config: vec![0],
                },
            );
            *items_for_team_mut(&world, team) = (30..52).collect();
            world
                .game_state
                .extras
                .destruction
                .lock()
                .rand
                .set_seed(i64::from(seed));
            let packets = SpawnPackets::default();
            for t in 1..=steps {
                *world.game_state.simulation_time.write() = t as f32;
                if t == 17 || t == 500 {
                    let lost = world
                        .active_unit_ids()
                        .into_iter()
                        .find(|id| world.enemies.get(id).is_some_and(|u| u.flag != 0.));
                    if let Some(id) = lost {
                        world.enemies.remove(&id);
                        world.unregister_unit_group(id);
                    }
                }
                if matches!(t, 3 | 38 | 375) {
                    *items_for_team_mut(&world, team) = (42..64).collect();
                }
                let count = world.enemies.len();
                teams::update(&world, &packets);
                spawns += world.enemies.len() - count;
                let read = t <= 40 || t % 13 == 0 || matches!(t, 375 | 376);
                trace.write_bool(read).unwrap();
                if read {
                    let stock = items_for_team(&world, team);
                    for amount in &stock {
                        trace.write_i(*amount).unwrap();
                    }
                    assert_eq!(stock.len(), 22);
                    if !editor && ((rule.build_ai && !pvp) || rule.fill_items) {
                        assert!(stock[3] > 1000);
                    }
                    if !editor && rule.build_ai && !pvp {
                        assert_eq!(stock[3], stock[21]);
                    }
                }
                trace.write_i(world.enemies.len() as i32).unwrap();
                let mut marked = 0;
                for id in world.active_unit_ids() {
                    let u = world.enemies.get(&id).unwrap().clone();
                    trace.write_s(u.unit_type).unwrap();
                    trace.write_f(u.x).unwrap();
                    trace.write_f(u.y).unwrap();
                    trace.write_f(u.rotation).unwrap();
                    trace.write_d(u.flag).unwrap();
                    trace
                        .write_bool(unit_uses_command_ai(Some(&world), &u))
                        .unwrap();
                    if u.flag != 0. {
                        assert!([WEST, EAST].contains(&(u.flag as i32)));
                        marked += 1;
                    }
                }
                assert_eq!(marked, if rule.prebuild_ai && !editor { 2 } else { 0 });
                let (a, b) = world.game_state.extras.destruction.lock().rand.state();
                trace.write_l(a as i64).unwrap();
                trace.write_l(b as i64).unwrap();
                ticks += 1;
            }
            let messages = packets.0.into_inner();
            let expected = if !editor && rule.prebuild_ai {
                if steps > 500 {
                    4
                } else {
                    3
                }
            } else {
                0
            };
            assert_eq!(messages.len(), expected);
            trace.write_i(expected as i32).unwrap();
            for body in messages {
                trace.write_i(body.len() as i32).unwrap();
                trace.extend(body);
            }
            if editor || mode == 8 {
                assert!(world.enemies.is_empty());
            }
        }
    }
    assert!(spawns > 140);
    eprintln!("team core rules ticks={ticks} created={spawns}");
    if let Some(path) = std::env::var_os("OXIDE_CORE_FIXTURES") {
        std::fs::write(std::path::Path::new(&path).join("team-cores.bin"), trace).unwrap();
    }
}

#[test]
fn assign_players_in_confirmation_order_and_rebalance_for_the_new_world() {
    use super::authority_tests::session;
    use crate::network::simulation::teams::assignment;
    let mut trace = Vec::new();
    let mut choices = [0; 256];
    for mode in 0..12 {
        for seed in 41..53 {
            let world = authority_world();
            let pvp = mode != 0;
            let waves = mode % 2 == 0;
            let default = if mode % 3 == 0 { 5 } else { 1 };
            let wave = if mode == 4 { 5 } else { 2 };
            let owners: &[u8] = match mode {
                0..=2 => &[1, 5, 2],
                3..=5 => &[5, 7, 1, 2],
                6 | 7 => &[255, 1, 5],
                8 | 9 => &[7, 5, 1],
                10 => &[2],
                _ => &[5],
            };
            let mut rules = world.wave_rules.write();
            rules.pvp = pvp;
            rules.default_team = default;
            rules.waves_enabled = waves;
            rules.wave_team = wave;
            trace.write_i(seed).unwrap();
            trace.write_bool(pvp).unwrap();
            trace.write_bool(waves).unwrap();
            trace.write_b(default).unwrap();
            trace.write_b(wave).unwrap();
            trace.write_b(owners.len() as u8).unwrap();
            drop(rules);
            for (i, &team) in owners.iter().enumerate() {
                let protect =
                    !(mode == 5 && team == 7 || mode == 7 && team == 1 || mode == 9 || mode == 11);
                world
                    .wave_rules
                    .write()
                    .team_rules
                    .entry(team)
                    .or_default()
                    .protect_cores = protect;
                trace.write_b(team).unwrap();
                trace.write_bool(protect).unwrap();
                let pos = (((i as i32) * 8 + 5) << 16) | 8;
                place(&world, pos, 339, team);
            }
            world
                .game_state
                .extras
                .destruction
                .lock()
                .rand
                .set_seed(i64::from(seed));
            // A connection may have a reserved unit while streaming its world.
            // Until ConnectConfirm it must not count towards team population.
            let pending = session(101);
            let profile = super::respawn::fresh_profile(
                &world,
                owners[0],
                pending.id,
                pending.unit_id,
                pending.uuid,
            );
            world.players.insert(profile.unit_id, profile);
            for id in 1..=12 {
                let actor = session(id);
                let team = assignment::join(&world, &actor.uuid, default);
                if mode == 0 {
                    assert_eq!(team, 5);
                }
                choices[team as usize] += 1;
                trace.write_b(team).unwrap();
                let profile = super::respawn::fresh_profile(
                    &world,
                    team,
                    id,
                    actor.unit_id,
                    actor.uuid.clone(),
                );
                world.players.insert(actor.unit_id, profile);
                world.player_sessions.insert(actor.unit_id, actor);
                assignment::confirmed(&world, id);
                assignment::confirmed(&world, id);
            }
            for id in [2, 6] {
                let actor = session(id);
                world.players.remove(&actor.unit_id);
                world.player_sessions.remove(&actor.unit_id);
                assignment::disconnected(&world, id);
            }
            let sessions = assignment::ordered_sessions(&world);
            assert_eq!(sessions.len(), 10);
            let mut next = world.wave_rules.read().clone();
            next.pvp = mode != 1;
            next.default_team = 7;
            next.waves_enabled = !waves;
            trace.write_bool(next.pvp).unwrap();
            let teams = assignment::reload(&world, &world, &next, &sessions);
            for (actor, team) in sessions.iter().zip(teams) {
                trace.write_b(actor.id as u8).unwrap();
                trace.write_b(team).unwrap();
            }
            let (a, b) = world.game_state.extras.destruction.lock().rand.state();
            trace.write_l(a as i64).unwrap();
            trace.write_l(b as i64).unwrap();
        }
    }
    assert!([1, 2, 5, 7, 255].into_iter().all(|i| choices[i] > 0));
    if let Some(dir) = std::env::var_os("OXIDE_CORE_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("assignment.bin"), trace).unwrap();
    }
}
