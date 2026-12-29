//! The receiver may have already moved this tick. A processor observes
//! the input slot separately from the payload being dismantled.
use super::*;
use crate::{
    game::content::{block_requirements, block_size},
    network::{
        buildings::{activity, block_footprint, payload::Motion, placement::after_placement},
        economy::inventory_total,
        outbound::NOOP,
    },
};
use std::collections::HashMap;

const CPU: i32 = 24 << 16 | 24;
const PERMUTATIONS: [[usize; 3]; 6] = [
    [0, 1, 2],
    [0, 2, 1],
    [1, 0, 2],
    [1, 2, 0],
    [2, 0, 1],
    [2, 1, 0],
];

#[test]
fn payload_lines_visit_their_sources_conveyors_and_work_slots_in_live_order() {
    let mut trace = Vec::new();
    let mut counts = [0; 5];
    let lines: [[i16; 4]; 6] = [
        [416, 398, 417, 216],
        [416, 399, 404, 216],
        [416, 400, 404, 216],
        [416, 401, 417, 236],
        [406, 398, 404, 317],
        [406, 400, 405, 236],
    ];
    trace.write_i((lines.len() * 12) as i32).unwrap();
    for [source, lane, sink, item] in lines {
        let x = 12 - i32::from(block_size(source)) / 2;
        let end = 16 + i32::from(block_size(sink)) / 2;
        let blocks = [source, lane, sink, 443];
        let positions = [x << 16 | 14, CELL, end << 16 | 14, CPU];
        let code = format!(
            "getblock building origin {x} 14
getblock building line 14 14
getblock building dest {end} 14
sensor built origin @progress
sensor moving line @payloadCount
sensor arrived dest @payloadCount
sensor refund dest @progress
end"
        );
        for perm in PERMUTATIONS {
            for early in [true, false] {
                let world = logic_test_world("payload line turns");
                world.wave_rules.write().planet =
                    if item == 216 { "serpulo" } else { "erekir" }.into();
                trace.write_s(item).unwrap();
                trace.write_utf(&code).unwrap();
                let [a, b, c] = perm;
                let order = if early { [a, 3, b, c] } else { [a, b, c, 3] };
                for (seq, i) in order.into_iter().enumerate() {
                    let block = blocks[i];
                    let position = positions[i];
                    trace.write_b(i as u8).unwrap();
                    trace.write_s(block).unwrap();
                    trace.write_i(position).unwrap();
                    let config = match i {
                        0 => {
                            let [hi, lo] = item.to_be_bytes();
                            vec![5, 1, hi, lo]
                        }
                        3 => config(&code, &[]),
                        _ => vec![0],
                    };
                    let occupied = block_footprint(&world, position, block).unwrap();
                    for &cell in &occupied {
                        assert!(world.tile_footprint.insert(cell, position).is_none());
                    }
                    let mut t = DynamicTile {
                        block,
                        position,
                        occupied,
                        config: config.clone(),
                        team: 1,
                        generation: seq as u64 + 1,
                        ..Default::default()
                    };
                    if block == 406 {
                        t.inventory = block_requirements(item)
                            .iter()
                            .map(|&(id, n)| (id as i16, 2 * n))
                            .collect();
                    }
                    world.tiles.insert(position, t);
                    after_placement(&world, position, &config);
                    if i == 0 {
                        assert_eq!(world.tiles.get(&position).unwrap().config, config);
                    }
                }
                let mut now = 240.;
                for tick in 0..180 {
                    let dt = [1., 1.5, 0.75, 1.25, 1.5][tick % 5];
                    now += dt;
                    *world.game_state.simulation_time.write() = now;
                    trace.write_f(dt).unwrap();
                    let mut power = HashMap::new();
                    for (i, &p) in positions[..3].iter().enumerate() {
                        let enabled = !(43..56).contains(&(tick + i * 14));
                        let supply = [1., 0.5, 1., 0., 1.][(tick / 10 + i * 3) % 5];
                        trace.write_bool(enabled).unwrap();
                        trace.write_f(supply).unwrap();
                        let mut t = world.tiles.get_mut(&p).unwrap();
                        t.enabled = enabled;
                        if matches!(t.block, 404..=407) {
                            t.power_stored = supply;
                            power.insert(p, supply);
                        }
                    }
                    activity::simulate_active_buildings(&world, &NOOP, dt, &power);
                    {
                        let state = world.logic_executors.get(&CPU).unwrap();
                        for name in ["built", "moving", "arrived", "refund"] {
                            trace.write_f(var_num(&state, name) as f32).unwrap();
                        }
                    }
                    counts[0] += 1;
                    for (i, &p) in positions[..3].iter().enumerate() {
                        let t = world.tiles.get(&p).unwrap();
                        let occupied = t.payload.is_some();
                        trace.write_bool(occupied).unwrap();
                        if occupied {
                            counts[i + 1] += 1;
                        }
                        let progress = match t.block {
                            398..=401 | 404 | 405 => t.payload_progress,
                            406 => t.production_progress,
                            _ => 0.,
                        };
                        trace.write_f(progress).unwrap();
                        trace.write_i(inventory_total(&t.inventory)).unwrap();
                        trace.write_b(t.rotation).unwrap();
                        if i != 1 {
                            let m = Motion::get(&t);
                            trace.write_f(m.x).unwrap();
                            trace.write_f(m.y).unwrap();
                        }
                        if matches!(t.block, 404 | 405) && t.payload_progress > 0. {
                            counts[4] += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(counts, [12960, 9132, 7248, 2762, 540]);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("payload-turns.bin"), trace).unwrap();
    }
}
