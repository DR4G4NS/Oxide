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
const POS: [i32; 7] = [
    (10 << 16) | 13,
    (10 << 16) | 14,
    (11 << 16) | 13,
    (12 << 16) | 13,
    (12 << 16) | 14,
    (13 << 16) | 13,
    (21 << 16) | 13,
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
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("display-turns.bin"), trace).unwrap();
    }
}
