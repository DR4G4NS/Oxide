//! Feed a Manifold and an unload point on the same update as
//! the world processor. The loader has an internal build timer but
//! exposes no progress sensor, even after a drone is lost.
use super::*;
use crate::network::{
    buildings::{activity, base, block_footprint, placement::after_placement},
    economy::stored_liquid_amount,
    outbound::NOOP,
};
use std::collections::HashMap;

const PROGRAM: &str = "getblock building home 10 15
getblock building drop 12 10
getblock building bin 15 10
sensor rate home @efficiency
sensor made home @progress
sensor fuel home @nitrogen
sensor pending drop @graphite
sensor stored bin @graphite
op strictEqual absent made null";
const POS: [i32; 4] = [10 << 16 | 15, 12 << 16 | 10, 15 << 16 | 10, 19 << 16 | 15];
#[test]
fn cargo_production_and_unloading_share_the_processor_clock() {
    let mut trace = Vec::new();
    trace.write_utf(PROGRAM).unwrap();
    let mut totals = [0; 4];
    for varying in [false, true] {
        for order in [
            [3, 0, 1, 2],
            [0, 3, 1, 2],
            [1, 3, 0, 2],
            [0, 2, 1, 3],
            [1, 0, 2, 3],
            [3, 1, 2, 0],
        ] {
            let world = logic_test_world("cargo turns");
            world.wave_rules.write().unit_cap = 8;
            for (seq, &i) in order.iter().enumerate() {
                let position = POS[i];
                let block = [281, 282, 346, 443][i];
                let config = if i == 3 {
                    config(PROGRAM, &[])
                } else {
                    vec![0]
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
                        health: crate::game::content::block_health(block),
                        ..Default::default()
                    },
                );
                after_placement(&world, position, &config);
                trace.write_b(i as u8).unwrap();
            }

            {
                let mut loader = world.tiles.get_mut(&POS[0]).unwrap();
                loader.stored_amount = -1;
                loader.production_progress = 0.8125;
                base::set_liquid(&mut loader, 9, 100.);
            }
            let mut previous = false;
            for tick in 0..540 {
                let dt = if varying {
                    [0.25, 1.75, 1., 2.][tick % 4]
                } else {
                    1.
                };
                *world.game_state.simulation_time.write() += dt;
                trace.write_f(dt).unwrap();
                let power = [1., 0., 0.25, 0.875, 0.5, 1.][(tick / 23) % 6];
                trace.write_f(power).unwrap();
                let id = {
                    let mut t = world.tiles.get_mut(&POS[0]).unwrap();
                    t.enabled = !(127..145).contains(&tick);
                    trace.write_bool(t.enabled).unwrap();
                    if tick == 53 {
                        t.modifiers.apply_slowdown(0.5, 35.25);
                    }
                    t.stored_amount
                };
                if tick == 220 && id > 0 {
                    world.enemies.remove(&id);
                    world.unregister_unit_group(id);
                }
                if matches!(tick, 0 | 245) {
                    world.tiles.get_mut(&POS[1]).unwrap().inventory = vec![(3, 100)];
                }
                let supply = HashMap::from([(POS[0], power)]);
                activity::simulate_active_buildings(&world, &NOOP, dt, &supply);
                {
                    let state = world.logic_executors.get(&POS[3]).unwrap();
                    for name in ["rate", "made", "fuel", "pending", "stored", "absent"] {
                        trace.write_f(var_num(&state, name) as f32).unwrap();
                    }
                    totals[0] += i32::from(var_num(&state, "rate") > 0.);
                    totals[1] += i32::from(var_num(&state, "absent") > 0.);
                }
                {
                    let t = world.tiles.get(&POS[0]).unwrap();
                    let live = t.stored_amount > 0;
                    trace.write_f(t.production_progress).unwrap();
                    trace.write_f(stored_liquid_amount(&t, 9)).unwrap();
                    trace.write_bool(live).unwrap();
                    totals[2] += i32::from(live && !previous);
                    previous = live;
                }
                for i in [1, 2] {
                    let amount = crate::network::economy::inventory_total(
                        &world.tiles.get(&POS[i]).unwrap().inventory,
                    );
                    trace.write_i(amount).unwrap();
                    if i == 2 && tick == 539 {
                        totals[3] += amount;
                    }
                }
            }
        }
    }
    assert_eq!(totals, [4830, 6456, 12, 2400]);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("cargo-turns.bin"), trace).unwrap();
    }
}
