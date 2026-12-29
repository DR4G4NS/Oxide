//! Compare the observation and control of both sides of a supply line
//! before and after the processor has added stock in the same frame.
use super::*;
use crate::network::{
    buildings::{activity, base, block_footprint, landing, placement::after_placement},
    economy::{inventory_total, stored_liquid_amount},
    outbound::NOOP,
    simulation::remaining,
};
use std::collections::HashMap;

const PROGRAM: &str = "getblock building pod 9 10
getblock building dock 19 10
sensor cargo pod @copper
sensor charged pod @progress
sensor landed dock @copper
sensor level dock @water
setprop @copper pod 100
end";

const POS: [i32; 3] = [(9 << 16) | 10, (19 << 16) | 10, (14 << 16) | 18];

#[test]
fn landing_and_launch_turns_interleave_with_processor_stock_and_cooling_draws() {
    let mut trace = Vec::new();
    trace.write_utf(PROGRAM).unwrap();
    let mut totals = [0; 3];
    for pad in [426, 427] {
        for varying in [false, true] {
            for order in [[2, 0, 1], [0, 2, 1], [1, 2, 0], [1, 0, 2]] {
                let world = logic_test_world("pad turns");
                world.wave_rules.write().allow_edit_world_processors = true;
                let power = HashMap::from([(POS[0], 1.)]);
                trace.write_s(pad).unwrap();
                for (seq, &i) in order.iter().enumerate() {
                    let position = POS[i];
                    let block = [pad, 428, 443][i];
                    let config = match i {
                        2 => config(PROGRAM, &[]),
                        1 => vec![5, 0, 0, 0],
                        _ => vec![0],
                    };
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
                            config: config.clone(),
                            power_stored: 1.,
                            ..Default::default()
                        },
                    );
                    after_placement(&world, position, &config);
                    trace.write_b(i as u8).unwrap();
                }
                for tick in 0..320 {
                    let dt = if varying {
                        [0.25, 1.75, 1., 2.][tick % 4]
                    } else {
                        1.
                    };
                    trace.write_f(dt).unwrap();
                    *world.game_state.simulation_time.write() += dt;
                    let supply = tick % 80 == 1;
                    if supply {
                        let mut pad_tile = world.tiles.get_mut(&POS[0]).unwrap();
                        pad_tile.production_progress = if pad == 426 { 1199. } else { 1799. };
                        if pad == 427 {
                            base::set_liquid(&mut pad_tile, 2, 40.);
                        }
                    }
                    if tick == 0 || tick == 177 {
                        let mut dock = world.tiles.get_mut(&POS[1]).unwrap();
                        dock.inventory.clear();
                        base::set_liquid(&mut dock, 0, 1500.);
                    }
                    let extras = &world.game_state.extras;
                    extras.destruction.lock().rand.set_seed(9123 + tick as i64);
                    activity::simulate_active_buildings(&world, &NOOP, dt, &power);
                    remaining::simulate_remaining(&world, &NOOP, dt);
                    trace
                        .write_l(extras.destruction.lock().rand.next_long())
                        .unwrap();
                    {
                        let state = world.logic_executors.get(&POS[2]).unwrap();
                        for name in ["cargo", "charged", "landed", "level"] {
                            trace.write_f(var_num(&state, name) as f32).unwrap();
                        }
                        totals[0] += i32::from(var_num(&state, "landed") > 0.);
                    }
                    let launch = world.tiles.get(&POS[0]).unwrap().clone();
                    let dock = world.tiles.get(&POS[1]).unwrap().clone();
                    trace.write_i(inventory_total(&launch.inventory)).unwrap();
                    trace.write_i(inventory_total(&dock.inventory)).unwrap();
                    trace.write_f(landing::progress(&launch)).unwrap();
                    trace.write_f(stored_liquid_amount(&dock, 0)).unwrap();
                    totals[1] += i32::from(inventory_total(&dock.inventory) > 0);
                    totals[2] += extras.launches.lock().len() as i32;
                    extras.launches.lock().clear();
                }
            }
        }
    }
    assert_eq!(totals, [652, 656, 64]);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("pad-turns.bin"), trace).unwrap();
    }
}
