//! A bridge joins two banks of screens. Its removal must leave each
//! bank with the operations previously sent to its own root.
use super::*;
use crate::network::{
    buildings::{
        activity, block_footprint,
        placement::{after_placement, remove_building_from_world},
    },
    outbound::NOOP,
    world::{stamp_new_building, DynamicWorld},
};
use std::collections::HashMap;

const PROGRAM: &str = "getblock building east 12 13
getblock building west 10 13
sensor sizeX east @displayWidth
sensor sizeY east @displayHeight
sensor span west @displayWidth
drawflush east
sensor first west @operations
sensor last east @operations
end";
const POS: [i32; 9] = [
    (10 << 16) | 13,
    (10 << 16) | 14,
    (11 << 16) | 13,
    (12 << 16) | 13,
    (12 << 16) | 14,
    (13 << 16) | 13,
    (21 << 16) | 13,
    (11 << 16) | 14,
    (11 << 16) | 15,
];

fn place(w: &DynamicWorld, index: usize, team: u8) {
    let position = POS[index];
    let block = if index == 6 { 443 } else { 439 };
    let config = if index == 6 {
        config(PROGRAM, &[])
    } else {
        vec![0]
    };
    let occupied = block_footprint(w, position, block).unwrap();
    for &cell in &occupied {
        assert!(w.tile_footprint.insert(cell, position).is_none());
    }
    let mut t = DynamicTile {
        position,
        block,
        occupied,
        team,
        config: config.clone(),
        health: crate::game::content::block_health(block),
        ..Default::default()
    };
    stamp_new_building(w, &mut t);
    assert!(w.tiles.insert(position, t).is_none());
    after_placement(w, position, &config);
}

#[test]
fn linked_screens_refresh_on_a_friendly_panel_turn() {
    let mut trace = Vec::new();
    trace.write_utf(PROGRAM).unwrap();
    let mut totals = [0; 3];
    for side in [1, 2] {
        for reverse in [false, true] {
            for shift in 0..7 {
                let w = logic_test_world("tileable displays");
                for i in 0..7 {
                    let index = (shift + if reverse { 6 - i } else { i }) % 7;
                    let team = if index == 5 { side } else { 1 };
                    trace.write_b(index as u8).unwrap();
                    trace.write_b(team).unwrap();
                    place(&w, index, team);
                }
                for tick in 0..192 {
                    let bridge = match tick {
                        24 | 72 | 120 => 0,
                        48 | 144 => 1,
                        96 => 2,
                        _ => 3,
                    };
                    trace.write_b(bridge).unwrap();
                    match bridge {
                        0 => {
                            remove_building_from_world(&w, POS[2]).unwrap();
                        }
                        1 | 2 => place(&w, 2, bridge),
                        _ => {}
                    }
                    *w.game_state.simulation_time.write() += 1.;
                    activity::simulate_active_buildings(&w, &NOOP, 1., &HashMap::new());
                    let state = w.logic_executors.get(&POS[6]).unwrap();
                    for name in ["sizeX", "sizeY", "span", "first", "last"] {
                        let n = var_num(&state, name) as f32;
                        trace.write_f(n).unwrap();
                    }
                    totals[0] += i32::from(var_num(&state, "span") > 20.);
                    totals[1] += i32::from(var_num(&state, "sizeX") == 52.);
                    totals[2] += i32::from(var_num(&state, "first") != var_num(&state, "last"));
                }
            }
        }
    }
    assert_eq!(totals, [2632, 1351, 2968]);
    corners(&mut trace);
    compare_preexisting_neighbors();
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("display-turns.bin"), trace).unwrap();
    }
}

// Form an L with the elbow placed first, in between or last. The
// missing lower-left corner can make either arm the shared root.
fn corners(trace: &mut Vec<u8>) {
    let mut totals = [0; 3];
    for (a, b) in [(1, 2), (2, 4), (4, 8), (8, 1)] {
        for order in [
            [7, a, b],
            [7, b, a],
            [a, 7, b],
            [b, 7, a],
            [a, b, 7],
            [b, a, 7],
        ] {
            let w = logic_test_world("panel corner");
            let view = WorldView {
                world: &w,
                processor_pos: 0,
                out: &NOOP,
            };
            let panel = |i: usize| LVar::new_obj("panel", LObject::Building(POS[i]));
            let read = |i| {
                let SensorValue::Num(v) = view.sensor(&panel(i), LAccess::Operations) else {
                    panic!()
                };
                v as i32
            };
            for index in order {
                trace.write_i(POS[index]).unwrap();
                place(&w, index, 1);
                for _ in 0..index {
                    view.draw_flush(&panel(index), &[], true);
                }
            }
            activity::simulate_active_buildings(&w, &NOOP, 1., &HashMap::new());
            let before = read(7);
            totals[if before == 7 {
                0
            } else if before == a as i32 {
                1
            } else {
                2
            }] += 1;
            view.draw_flush(&panel(a), &[], true);
            trace.write_i(read(b)).unwrap();
            remove_building_from_world(&w, POS[7]).unwrap();
            view.draw_flush(&panel(a), &[], true);
            trace.write_i(read(b)).unwrap();
            activity::simulate_active_buildings(&w, &NOOP, 1., &HashMap::new());
            for index in order {
                if index != 7 {
                    trace.write_i(read(index)).unwrap();
                }
            }
        }
    }
    assert_eq!(totals, [6, 9, 9]);
}

fn compare_preexisting_neighbors() {
    use crate::network::codec::Reads;
    let Some(dir) = std::env::var_os("OXIDE_DISPLAY_READBACK") else {
        return;
    };
    let bytes = std::fs::read(std::path::Path::new(&dir).join("display-identity.bin")).unwrap();
    let mut input = bytes.as_slice();
    for trial in 0..64 {
        let w = logic_test_world("existing panel neighbours");
        for (n, index) in [7, 1, 2].into_iter().enumerate() {
            place(&w, index, 1);
            // The upper word keeps group order independent of the local
            // identity that the temporary neighbour set uses for hashing.
            let hash = u64::from(input.read_i().unwrap() as u32);
            w.tiles.get_mut(&POS[index]).unwrap().generation = (((n + 1) as u64) << 32) | hash;
        }
        w.logic_display_commands.clear();
        let view = WorldView {
            world: &w,
            processor_pos: 0,
            out: &NOOP,
        };
        let panel = |i: usize| LVar::new_obj("panel", LObject::Building(POS[i]));
        for (n, index) in [7, 1, 2].into_iter().enumerate() {
            for _ in 0..=n {
                view.draw_flush(&panel(index), &[], true);
            }
        }
        activity::simulate_active_buildings(&w, &NOOP, 1., &HashMap::new());
        let expected = input.read_i().unwrap();
        assert!([2, 3].contains(&expected));
        assert_eq!(
            view.sensor(&panel(7), LAccess::Operations),
            SensorValue::Num(expected.into()),
            "layout {trial}"
        );
    }
    assert!(input.is_empty());
}
