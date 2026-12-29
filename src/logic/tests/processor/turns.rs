//! Logic can see both sides of a delivery. An idle conveyor can also
//! move the last building ahead of an earlier one during this update.
use super::*;
use crate::network::{
    buildings::{construction::block_footprint, placement::after_placement},
    economy::inventory_count,
    outbound::NOOP,
    simulation::frame,
};

const PROGRAM: &str = "sensor carried conveyor1 @totalItems\nsensor stock vault1 @copper\nsensor was conveyor1 @enabled\nop add loops loops 1\nop mod phase loops 17\nop greaterThan spin phase 4\ncontrol enabled conveyor1 spin 0 0 0\nend";
const POS: [i32; 5] = [
    (10 << 16) | 8,
    (11 << 16) | 11,
    (12 << 16) | 11,
    (14 << 16) | 11,
    (10 << 16) | 15,
];
const ORDERS: [[usize; 5]; 4] = [
    [4, 1, 2, 3, 0],
    [1, 4, 0, 2, 3],
    [0, 2, 3, 4, 1],
    [0, 1, 2, 3, 4],
];

fn trace(output: &mut Vec<u8>, id: i16, layout: usize, varying: bool) -> i32 {
    let world = logic_test_world("logic-turns");
    world.wave_rules.write().can_game_over = false;
    let blocks = [257, 412, 257, 346, id];
    output.write_s(id).unwrap();
    for (i, &index) in ORDERS[layout].iter().enumerate() {
        let position = POS[index];
        let block = blocks[index];
        output.write_b(index as u8).unwrap();
        let config = if index == 4 {
            config(PROGRAM, &[("conveyor1", 2, -4), ("vault1", 4, -4)])
        } else {
            vec![0]
        };
        world.tiles.insert(
            position,
            DynamicTile {
                position,
                block,
                occupied: block_footprint(&world, position, block).unwrap(),
                team: 1,
                generation: if layout == 3 { 0 } else { i as u64 + 1 },
                config,
                ..Default::default()
            },
        );
        after_placement(&world, position, &[]);
    }
    let mut stock = 0;
    for tick in 0..144 {
        let delta = if varying {
            [1., 2.25, 0.5, 0.25][tick % 4]
        } else {
            1.
        };
        let on = !(20..102).contains(&tick);
        output.write_f(delta).unwrap();
        output.write_b(on as u8).unwrap();
        world.tiles.get_mut(&POS[1]).unwrap().config = if on { vec![5, 0, 0, 0] } else { vec![0] };
        frame::update(&world, &NOOP, delta);
        {
            let state = world.logic_executors.get(&POS[4]).unwrap();
            for key in ["carried", "stock", "was", "loops"] {
                output.write_i(var_num(&state, key) as i32).unwrap();
            }
            output.write_f(state.accumulator).unwrap();
            if id == 432 && layout == 2 && !varying && tick == 45 {
                // The preceding conveyor has just delivered the first stack.
                assert_eq!(var_num(&state, "carried"), 0.);
                assert_eq!(var_num(&state, "stock"), 1.);
            }
            if id == 432 && varying && tick == 1 {
                // A long update deposits the next budget only once.
                assert_eq!(var_num(&state, "loops"), 0.);
                assert_eq!(state.accumulator, 4.5);
            }
        }
        {
            let belt = world.tiles.get(&POS[2]).unwrap();
            output.write_i(belt.conveyor_items.len() as i32).unwrap();
            output.write_b(belt.enabled as u8).unwrap();
        }
        stock = inventory_count(&world.tiles.get(&POS[3]).unwrap().inventory, 0);
        output.write_i(stock).unwrap();
        let group = world.game_state.extras.buildings.lock();
        for (i, &index) in ORDERS[layout].iter().enumerate() {
            let generation = if layout == 3 { 0 } else { i as u64 + 1 };
            output
                .write_i(group.slot(POS[index], generation).map_or(-1, |s| s as i32))
                .unwrap();
        }
    }
    stock
}

#[test]
fn processors_sample_belts_at_their_live_building_slot() {
    let mut output = Vec::new();
    output.write_utf(PROGRAM).unwrap();
    let mut deliveries = 0;
    for id in [432, 433, 443] {
        for varying in [false, true] {
            for layout in 0..ORDERS.len() {
                deliveries += trace(&mut output, id, layout, varying);
            }
        }
    }
    assert_eq!(deliveries, 64);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("logic-turns.bin"), output).unwrap();
    }
}
