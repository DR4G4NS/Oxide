use super::{erekir_test_world, erekir_tile};
use crate::{
    game::block_names::block_id_from_name,
    network::{
        codec::{read_tcp_packet, Writes},
        outbound::FrameEmit,
        protocol::{COMPLETE_OBJECTIVE_PACKET_ID, SET_FLAG_PACKET_ID},
        simulation::objectives::{advance, restore_flags},
        units::{parse_wave_rules, serialize_live_rules_json},
        world::{register_team_core, unregister_team_core, EnemyUnit, TeamCore},
    },
};
use parking_lot::Mutex;
use serde_json::json;

#[derive(Default)]
struct Sink(Mutex<Vec<Vec<u8>>>);
impl FrameEmit for Sink {
    fn broadcast(&self, b: Vec<u8>) {
        self.0.lock().push(read_tcp_packet(b.as_slice()).unwrap());
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

fn scenario(team: u8, wave: u8, multiplier: f32) -> String {
    let mut data = json!({
        "defaultTeam":team,"waveTeam":wave,"objectiveTimerMultiplier":multiplier,
        "objectiveFlags":{"values":["start","premise","both"]},
        "objectives":[
            {"class":"Flag","flag":"cleared"},
            {"class":"CommandMode","flagsRemoved":["start","both"],"flagsAdded":["both","orders"]},
            {"class":"Flag","flag":"orders","parents":[1],"hidden":true},
            {"class":"Timer","duration":7.75,"countup":1.25,"parents":[2],
             "completionLogicCode":"setflag \"scripted\" true\nsetflag \"scripted\" 1\nsetflag \"both\" 0"},
            {"class":"Flag","flag":"scripted","parents":[1,3]},
            {"class":"Item","item":"lead","amount":20},
            {"class":"CoreItem"},
            {"class":"BuildCount","block":"router","count":3},
            {"class":"UnitCount","count":2},
            {"class":"DestroyUnits","count":2},
            {"class":"DestroyBlock","pos":{"x":14,"y":18},"team":wave},
            {"class":"DestroyBlocks","positions":[{"x":10,"y":9},{"x":12,"y":18}],"team":wave},
            {"class":"DestroyCore","flagsAdded":["cleared"]},
            {"class":"Flag","flag":"start"},
            {"class":"Research","content":"copper"},
            {"class":"Research","content":"silicon"},
            {"class":"Produce","content":"water"},
            {"class":"Produce","content":"plastanium"},
            {"class":"Timer","duration":10,"parents":[0,3,4,5,6,7,8,9,10,11,12,14,16],"flagsAdded":["final"]},
            {"class":"Timer","completed":true,"duration":12,"countup":22,"flagsAdded":["spent"]},
            {"class":"Flag","flag":"premise","parents":[20]},
            {"class":"Flag","flag":"premise","parents":[-1,99],"details":"retained"},
            {"class":"Timer","parents":[12],"duration":9.65},
            {"class":"Flag","flag":"orders","parents":[22],"flagsRemoved":["orders"],"flagsAdded":["after"]},
            {"class":"Flag","flag":"after","completionLogicCode":"getflag ok \"final\"\nsetflag \"late\" ok"}
        ]
    });
    for entry in data["objectives"].as_array_mut().unwrap() {
        if entry.get("parents").is_none() {
            entry["parents"] = json!([]);
        }
        entry["editorPos"] = json!(12345);
    }
    data.to_string()
}

#[test]
fn objective_graph_tracks_live_statistics_flags_scripts_dependencies_and_reload() {
    let mut trace = vec![];
    let mut counts = [0; 6];
    let block = block_id_from_name("router").unwrap();
    let key = |x, y| x << 16 | y;
    for n in 0..16 {
        let team = if n % 2 == 0 { 1 } else { 4 };
        let wave = if n % 4 < 2 { 2 } else { 5 };
        let scale = [0.25, 1., 1.75, 3.5][n / 4];
        let input = scenario(team, wave, scale);
        let world = erekir_test_world();
        let out = Sink::default();
        *world.wave_rules.write() = parse_wave_rules(&input);
        restore_flags(&world, &[]);
        assert_eq!(world.wave_rules.read().objectives.len(), 25);
        trace.write_typeio_string(Some(&input)).unwrap();
        for (i, side) in [team, wave, 3].into_iter().enumerate() {
            register_team_core(
                &world,
                side,
                TeamCore {
                    position: key(3, 3 + 5 * i as i32),
                    block: 339,
                    health: 1100.,
                    max_health: 1100.,
                },
            );
        }
        for p in [key(14, 18), key(10, 9), key(12, 18)] {
            let mut tile = erekir_tile(p, block, 0);
            tile.team = wave;
            world.tiles.insert(p, tile);
        }
        counts[0] += 1;
        for tick in 1..=108 {
            let dt = if n % 2 == 0 {
                1.
            } else {
                [0.25, 0.5, 1., 1.75, 2.5][tick % 5]
            };
            trace.write_f(dt).unwrap();
            let mut items = vec![0; 22];
            items[1] = (tick as i32 * 3).min(24);
            if team == 1 {
                *world.game_state.core_items.write() = items;
            } else {
                world.game_state.team_items.insert(team, items);
            }
            {
                let mut stats = world.game_state.game_stats.write();
                stats.core_item_count = vec![(0, (tick / 4) as u32)];
                stats.placed_block_count = vec![(block, (tick / 6) as u32)];
                stats.enemy_units_destroyed = (tick / 8) as u32;
            }
            if matches!(tick, 4 | 11) {
                world.enemies.insert(
                    tick as i32,
                    EnemyUnit {
                        id: tick as i32,
                        unit_type: 0,
                        health: 100.,
                        team,
                        ..Default::default()
                    },
                );
            }
            match tick {
                9 => {
                    world.tiles.get_mut(&key(14, 18)).unwrap().team = team;
                }
                13 => {
                    world.tiles.remove(&key(10, 9));
                }
                24 => {
                    world.tiles.remove(&key(12, 18));
                }
                28 => {
                    unregister_team_core(&world, wave, key(3, 8));
                }
                _ => {}
            }
            let before = world.wave_rules.read().objectives.clone();
            advance(&world, &out, dt);
            let rules = world.wave_rules.read();
            let completed: Vec<_> = rules
                .objectives
                .iter()
                .enumerate()
                .filter(|(i, o)| o.complete && !before[*i].complete)
                .map(|(i, _)| i as i32)
                .collect();
            let mut frames = vec![];
            let packets = std::mem::take(&mut *out.0.lock());
            trace.write_s(packets.len() as i16).unwrap();
            for packet in packets {
                match packet[0] {
                    COMPLETE_OBJECTIVE_PACKET_ID => {
                        frames.push(i32::from_be_bytes(packet[1..].try_into().unwrap()));
                        counts[2] += 1;
                    }
                    SET_FLAG_PACKET_ID => counts[3] += 1,
                    id => panic!("unexpected objective event {id}"),
                }
                trace.write_s(packet.len() as i16).unwrap();
                trace.extend_from_slice(&packet);
            }
            assert_eq!(frames, completed);
            for o in rules.objectives.iter() {
                trace.write_b(u8::from(o.complete)).unwrap();
                trace.write_f(o.progress).unwrap();
                counts[4] += 1;
            }
            trace.write_s(rules.objective_flags.len() as i16).unwrap();
            for flag in &rules.objective_flags {
                trace.write_typeio_string(Some(flag)).unwrap();
            }
            let reload = matches!(tick, 6 | 23 | 34 | 60 | 108);
            trace.write_b(u8::from(reload)).unwrap();
            if reload {
                let json = serialize_live_rules_json(&input, &rules);
                let copy = parse_wave_rules(&json);
                assert_eq!(rules.objectives, copy.objectives);
                assert_eq!(rules.objective_flags, copy.objective_flags);
                trace.write_typeio_string(Some(&json)).unwrap();
                drop(rules);
                *world.wave_rules.write() = copy;
                counts[5] += 1;
            }
            counts[1] += 1;
        }
        let rules = world.wave_rules.read();
        assert!(
            rules.objective_flags.contains("final") && rules.objective_flags.contains("scripted"),
            "{:?}",
            rules.objective_flags
        );
        assert!(!rules.objective_flags.contains("spent"));
        assert!(!rules.objectives[20].complete);
    }
    assert_eq!(counts, [16, 1728, 320, 34, 43200, 80]);
    if let Ok(dir) = std::env::var("OXIDE_OBJECTIVE_FIXTURES") {
        eprintln!("objectives trace {counts:?}");
        std::fs::write(std::path::Path::new(&dir).join("objectives.bin"), trace).unwrap();
    }
}

#[test]
fn objective_clock_pauses_in_editor_and_final_completion_is_quiet() {
    let world = erekir_test_world();
    let out = Sink::default();
    *world.wave_rules.write() = parse_wave_rules(
        r#"{editor:true,objectiveFlags:{values:[old]},objectives:[{class:Timer,duration:2,parents:[]},{class:CommandMode,parents:[0],flagsAdded:[complete],flagsRemoved:[old]}]}"#,
    );
    restore_flags(&world, &[("restored".to_string(), 2.)]);
    assert!(world.wave_rules.read().objective_flags.contains("restored"));
    assert!(world.wave_rules.read().objective_flags.contains("old"));
    assert!(!advance(&world, &out, 10.));
    assert_eq!(world.wave_rules.read().objectives[0].progress, 0.);
    world.wave_rules.write().editor = false;
    assert!(advance(&world, &out, 1.));
    assert!(out.0.lock().is_empty());
    assert!(advance(&world, &out, 1.));
    assert_eq!(out.0.lock().len(), 2);
    assert!(world.wave_rules.read().objective_flags.contains("complete"));
    assert!(!world.wave_rules.read().objective_flags.contains("old"));
    for _ in 0..240 {
        assert!(!advance(&world, &out, 1.));
    }
    assert_eq!(out.0.lock().len(), 2);
}
