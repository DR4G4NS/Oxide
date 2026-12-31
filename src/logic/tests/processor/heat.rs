//! A processor can sample or shut a heater between two conductor updates.
use super::*;
use crate::network::{
    buildings::{construction::block_footprint, placement::after_placement},
    outbound::NOOP,
    simulation::frame,
};

const PROGRAM: &str = "getblock building heater 9 16
getblock building left 10 15
getblock building right 13 16
getblock building split 16 16
getblock building plant 19 16
sensor input heater @heat
sensor first left @heat
sensor second right @heat
sensor divided split @heat
sensor received plant @heat
op add changes changes 1
op mod phase changes 15
op lessThan active phase 8
control enabled heater active 0 0 0
end";
const SITES: [(i16, i32, i32); 6] = [
    (418, 9, 16),
    (207, 10, 15),
    (206, 13, 16),
    (208, 16, 16),
    (201, 19, 16),
    (443, 11, 21),
];
fn key(i: usize) -> i32 {
    SITES[i].1 << 16 | SITES[i].2
}

#[test]
fn heat_sources_relays_and_consumers_share_live_turns_with_processors() {
    let mut trace = Vec::new();
    trace.write_utf(PROGRAM).unwrap();
    for reversed in [false, true] {
        for varying in [false, true] {
            for slot in 0..6 {
                let world = logic_test_world("heat sampling");
                world.wave_rules.write().can_game_over = false;
                let mut order: Vec<_> = (0..5).collect();
                if reversed {
                    order.reverse();
                }
                order.insert(slot, 5);
                for (seq, &index) in order.iter().enumerate() {
                    let position = key(index);
                    let (block, x, y) = SITES[index];
                    trace.write_b(index as u8).unwrap();
                    trace.write_s(block).unwrap();
                    trace.write_i(x).unwrap();
                    trace.write_i(y).unwrap();
                    let occupied = block_footprint(&world, position, block).unwrap();
                    for &cell in &occupied {
                        assert!(world.tile_footprint.insert(cell, position).is_none());
                    }
                    world.tiles.insert(
                        position,
                        DynamicTile {
                            position,
                            block,
                            occupied,
                            team: 1,
                            generation: seq as u64 + 1,
                            config: if index == 5 {
                                config(PROGRAM, &[])
                            } else {
                                vec![0]
                            },
                            ..Default::default()
                        },
                    );
                    after_placement(&world, position, &[]);
                }
                let mut prior = false;
                let mut changes = 0;
                for tick in 0..192 {
                    let delta = if varying {
                        [1., 0.25, 1.75, 0.5][tick % 4]
                    } else {
                        1.
                    };
                    let enabled = !(71..85).contains(&tick);
                    trace.write_f(delta).unwrap();
                    trace.write_bool(enabled).unwrap();
                    world.tiles.get_mut(&key(2)).unwrap().enabled = enabled;
                    frame::update(&world, &NOOP, delta);
                    {
                        let state = world.logic_executors.get(&key(5)).unwrap();
                        for name in ["input", "first", "second", "divided", "received", "changes"] {
                            trace.write_f(var_num(&state, name) as f32).unwrap();
                        }
                    }
                    let on = world.tiles.get(&key(0)).unwrap().enabled;
                    trace.write_bool(on).unwrap();
                    changes += i32::from(on != prior);
                    prior = on;
                    let view = WorldView {
                        world: &world,
                        processor_pos: key(5),
                        out: &NOOP,
                    };
                    for ix in 0..5 {
                        let target = LVar::new_obj("", LObject::Building(key(ix)));
                        let SensorValue::Num(amount) = view.sensor(&target, LAccess::Heat) else {
                            panic!("heat")
                        };
                        trace.write_f(amount as f32).unwrap();
                    }
                }
                assert!(changes >= 6, "source changed {changes} times");
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("heat-turns.bin"), trace).unwrap();
    }
}
