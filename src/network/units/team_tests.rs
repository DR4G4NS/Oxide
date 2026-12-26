//! Check per-team work that runs between the global clock and entity updates.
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
