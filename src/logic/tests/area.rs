use super::{compile, logic_test_world, ExecutorState, WorldView};
use crate::network::{
    buildings::{area, placement::after_placement},
    codec::{read_tcp_packet, Writes},
    outbound::FrameEmit,
    protocol::SET_MAP_AREA_PACKET_ID,
    units::{integrate_world_velocity, parse_wave_rules, serialize_live_rules_json},
    world::{DynamicTile, DynamicWorld, EnemyUnit},
};
use parking_lot::Mutex;
use std::sync::atomic::Ordering;

#[derive(Default)]
struct Sink(Mutex<Vec<Vec<u8>>>);
impl FrameEmit for Sink {
    fn broadcast(&self, frame: Vec<u8>) {
        self.0
            .lock()
            .push(read_tcp_packet(frame.as_slice()).unwrap());
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

const BLOCKS: [(i32, i32, i16, u8); 10] = [
    (4, 4, 266, 1),
    (8, 9, 266, 1),
    (20, 18, 257, 1),
    (21, 18, 257, 2),
    (12, 12, 325, 2),
    (25, 25, 431, 1),
    (3, 21, 446, 1),
    (21, 6, 443, 1),
    (9, 8, 257, 0),
    (2, 2, 266, 2),
];

fn place(world: &DynamicWorld, (x, y, block, team): (i32, i32, i16, u8)) -> i32 {
    let key = x << 16 | y;
    world.tiles.insert(
        key,
        DynamicTile {
            position: key,
            block,
            team,
            enabled: true,
            ..Default::default()
        },
    );
    after_placement(world, key, &[]);
    key
}

fn run(world: &DynamicWorld, out: &Sink, source: &str, privileged: bool) {
    let mut state = ExecutorState::new(compile(source).unwrap(), vec![]);
    state.privileged = privileged;
    state.run_tick(
        Some(&WorldView {
            world,
            processor_pos: 21 << 16 | 6,
            out,
        }),
        1,
    );
}

#[test]
fn map_area_applies_once_and_preserves_switches_and_the_previous_rectangle() {
    let world = logic_test_world("area");
    let out = Sink::default();
    let keys = BLOCKS.map(|row| place(&world, row));
    let enabled = |i: usize| world.tiles.get(&keys[i]).unwrap().enabled;
    world.tiles.get_mut(&keys[5]).unwrap().enabled = false;
    world.tiles.get_mut(&keys[6]).unwrap().enabled = false;
    world.tiles.get_mut(&keys[2]).unwrap().enabled = false;
    let shrink = "setrule mapArea 0 8.7 9.6 12.49 9.1";
    run(&world, &out, shrink, false);
    assert!(!world.wave_rules.read().limit_map_area);
    assert!(out.0.lock().is_empty());
    run(&world, &out, shrink, true);
    assert!(world.wave_rules.read().limit_map_area);
    assert!(!enabled(0) && enabled(1) && enabled(2) && !enabled(3));
    assert!(enabled(4) && !enabled(5) && !enabled(6) && enabled(7) && !enabled(8));
    world.tiles.get_mut(&keys[1]).unwrap().enabled = false;
    let new_tile = place(&world, (27, 3, 266, 1));
    assert!(!world.tiles.get(&new_tile).unwrap().enabled);
    run(&world, &out, shrink, true);
    assert_eq!(out.0.lock().len(), 1);
    run(&world, &out, "setrule mapArea 0 -1 -2 42 52", true);
    assert!(!world.wave_rules.read().limit_map_area);
    assert_eq!(world.wave_rules.read().limit_x, 8);
    assert!(enabled(0) && !enabled(1) && enabled(3));
    assert!(!enabled(5) && !enabled(6) && !enabled(8));
    assert!(world.tiles.get(&new_tile).unwrap().enabled);
    assert_eq!(out.0.lock().len(), 2);
    assert!(world.persistence_dirty.load(Ordering::Relaxed));
    assert!(!world.game_state.rules_dirty.load(Ordering::Relaxed));
}

#[test]
fn map_area_load_applies_environment_and_disable_outside_area_overrides() {
    let world = logic_test_world("area-load");
    let key = place(&world, BLOCKS[0]);
    let mut rules =
        parse_wave_rules("{limitMapArea:true,limitX:8,limitY:9,limitWidth:12,limitHeight:9}");
    *world.wave_rules.write() = rules.clone();
    area::loaded(&world);
    assert!(!world.tiles.get(&key).unwrap().enabled);
    let old = area::Area::from(&rules);
    rules
        .set_global_rule("disableOutsideArea", &serde_json::json!(false))
        .unwrap();
    area::changed(&world, old, area::Area::from(&rules));
    assert!(world.tiles.get(&key).unwrap().enabled);
    let old = area::Area::from(&rules);
    rules.env = 0;
    area::changed(&world, old, area::Area::from(&rules));
    assert!(!world.tiles.get(&key).unwrap().enabled);
}

#[test]
fn map_area_traces_rules_packets_block_resets_and_bounded_unit_motion() {
    let mut trace = vec![];
    let mut counts = [0_usize; 5];
    let steps = [
        [0, 0, 32, 32],
        [-6, -7, 50, 70],
        [8, 9, 12, 9],
        [8, 9, 12, 9],
        [5, 6, 22, 22],
        [-1, 7, 40, 21],
        [0, 7, 32, 21],
        [12, 12, 1, 1],
        [8, 8, 0, 0],
        [8, 8, -1, -2],
        [8, 9, 12, 9],
        [-2, -7, 60, 61],
        [0, 0, 32, 32],
        [16, 10, 40, 30],
    ];
    for flags in 0..8 {
        let mut world = logic_test_world("area-matrix");
        world.floors.fill(33);
        let out = Sink::default();
        let initial = serde_json::json!({
            "waves":flags&1!=0,"pvp":flags&2!=0,"disableOutsideArea":flags&4!=0
        })
        .to_string();
        *world.wave_rules.write() = parse_wave_rules(&initial);
        trace.write_typeio_string(Some(&initial)).unwrap();
        counts[0] += 1;
        let keys = BLOCKS.map(|row| place(&world, row));
        for (i, [x, y, w, h]) in steps.into_iter().enumerate() {
            if i == 0 {
                for k in [2, 5, 6] {
                    world.tiles.get_mut(&keys[k]).unwrap().enabled = false;
                }
            }
            if i == 3 {
                world.tiles.get_mut(&keys[1]).unwrap().enabled = false;
            }
            let code = format!("setrule mapArea 0 {x} {y} {w} {h}");
            run(&world, &out, &code, true);
            trace.write_typeio_string(Some(&code)).unwrap();
            let packets = std::mem::take(&mut *out.0.lock());
            assert!(packets.len() <= 1);
            trace.write_b(packets.len() as u8).unwrap();
            for packet in packets {
                assert_eq!(packet[0], SET_MAP_AREA_PACKET_ID);
                assert_eq!(packet.len(), 17);
                trace.extend(packet);
                counts[2] += 1;
            }
            let json = serialize_live_rules_json("{}", &world.wave_rules.read());
            let restored = parse_wave_rules(&json);
            assert_eq!(restored.disable_outside_area, flags & 4 != 0);
            assert_eq!(
                restored.limit_map_area,
                world.wave_rules.read().limit_map_area
            );
            trace.write_typeio_string(Some(&json)).unwrap();
            counts[1] += 1;
            for key in &keys {
                trace
                    .write_b(u8::from(world.tiles.get(key).unwrap().enabled))
                    .unwrap();
                counts[3] += 1;
            }
            for team in [1, 2] {
                for kind in [0, 15] {
                    for dt in [0.5, 1., 2.] {
                        for (x, y) in [(20., 37.), (129., 117.), (222., 235.)] {
                            let mut u = EnemyUnit {
                                team,
                                unit_type: kind,
                                x,
                                y,
                                health: 100.,
                                elevation: if kind == 15 { 1. } else { 0. },
                                ..Default::default()
                            };
                            integrate_world_velocity(&world, &out, &mut u, dt, 1.);
                            for n in [u.x, u.y, u.velocity_x, u.velocity_y] {
                                assert!(n.is_finite());
                                trace.write_f(n).unwrap();
                            }
                            counts[4] += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(counts, [8, 112, 72, 1120, 4032]);
    if let Some(root) = std::env::var_os("OXIDE_AREA_FIXTURES") {
        std::fs::write(std::path::Path::new(&root).join("area.bin"), trace).unwrap();
    }
}
