//! Regen projectors share pending repairs. Sample a radar and a shielded
//! wall before or after their own turn with a world processor.
use super::*;
use crate::network::{
    buildings::{activity, base, block_footprint, placement::after_placement},
    economy::stored_liquid_amount,
    outbound::NOOP,
};
use std::collections::HashMap;

const PROGRAM: &str = "getblock building barrier 14 15
getblock building scanner 17 13
sensor wallhp barrier @health
sensor walluse barrier @efficiency
sensor radarhp scanner @health
sensor radaruse scanner @efficiency
op add turns turns 1
end";
const POS: [i32; 5] = [
    (10 << 16) | 15,
    (12 << 16) | 10,
    (14 << 16) | 15,
    (17 << 16) | 13,
    (19 << 16) | 15,
];

#[test]
fn support_buildings_share_consumption_repair_and_processor_clock() {
    let mut trace = Vec::new();
    trace.write_utf(PROGRAM).unwrap();
    let mut totals = [0; 4];
    for varying in [false, true] {
        for order in [
            [4, 0, 1, 2, 3],
            [0, 4, 1, 2, 3],
            [3, 1, 4, 0, 2],
            [2, 4, 1, 3, 0],
            [2, 3, 0, 1, 4],
            [1, 3, 2, 0, 4],
        ] {
            let world = logic_test_world("support turns");
            for (seq, &i) in order.iter().enumerate() {
                let position = POS[i];
                let block = [253, 253, 244, 251, 443][i];
                let config = if i == 4 {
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
            // Start with enough previous activity to cross the old
            // checkpoint limit during an ordinary repair.
            world.tiles.get_mut(&POS[0]).unwrap().ammo_units = 998.;
            world.tiles.get_mut(&POS[0]).unwrap().inventory = vec![(11, 3)];
            world.tiles.get_mut(&POS[1]).unwrap().inventory.clear();
            for tick in 0..320 {
                let dt = if varying {
                    [0.25, 1.75, 1., 2.][tick % 4]
                } else {
                    1.
                };
                trace.write_f(dt).unwrap();
                *world.game_state.simulation_time.write() += dt;
                let mut power = HashMap::new();
                for (i, &pos) in POS.iter().take(4).enumerate() {
                    let supply = [1., 0., 0.25, 0.875, 0.5, 1.][(tick / 23 + i) % 6];
                    power.insert(pos, supply);
                    let mut t = world.tiles.get_mut(&pos).unwrap();
                    t.enabled = !(127..145).contains(&(tick + i * 3));
                    if matches!(tick, 0 | 190) {
                        match i {
                            0 | 1 => base::set_liquid(&mut t, 8, 10.),
                            2 => {
                                t.health = 300.;
                                t.shield = 35.;
                                t.production_progress = 8.5;
                            }
                            _ => t.health = 30.,
                        }
                    }
                    if tick == 53 {
                        t.modifiers.apply_slowdown(0.5, 35.25);
                    }
                    trace.write_f(supply).unwrap();
                    trace.write_bool(t.enabled).unwrap();
                }
                activity::simulate_active_buildings(&world, &NOOP, dt, &power);
                {
                    let state = world.logic_executors.get(&POS[4]).unwrap();
                    for name in ["wallhp", "walluse", "radarhp", "radaruse", "turns"] {
                        trace.write_f(var_num(&state, name) as f32).unwrap();
                    }
                    totals[0] += i32::from(var_num(&state, "walluse") > 0.);
                    totals[1] += i32::from(var_num(&state, "radaruse") > 0.);
                }
                for (i, &pos) in POS.iter().take(4).enumerate() {
                    let t = world.tiles.get(&pos).unwrap();
                    trace.write_bool(t.modifiers.power_ready.unwrap()).unwrap();
                    trace.write_f(t.health).unwrap();
                    match i {
                        0 | 1 => {
                            trace.write_f(stored_liquid_amount(&t, 8)).unwrap();
                            trace.write_f(t.transport_progress).unwrap();
                            trace.write_f(t.ammo_units).unwrap();
                        }
                        2 => {
                            trace.write_f(t.shield).unwrap();
                            trace.write_f(t.production_progress).unwrap();
                            totals[2] += i32::from(t.health > 300.);
                        }
                        _ => {
                            let Some(BuildingData::Radar { power, announced }) =
                                t.building_data.as_deref()
                            else {
                                panic!()
                            };
                            trace.write_f(t.production_progress).unwrap();
                            trace.write_f(*power).unwrap();
                            trace.write_f(*announced).unwrap();
                            totals[3] += i32::from(*announced > 0.);
                        }
                    }
                }
            }
            let time = world.tiles.get(&POS[0]).unwrap().ammo_units;
            assert!(time > 1000.);
            let path = crate::network::wire::persistence::tile_tests::checkpoint(&world);
            let saved =
                crate::network::wire::persistence::load_tiles(&path, Some((32, 32))).unwrap();
            std::fs::remove_file(path).unwrap();
            assert_eq!(saved.tiles.get(&POS[0]).unwrap().ammo_units, time);
        }
    }
    assert_eq!(totals, [3258, 3051, 3822, 3714]);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("support-turns.bin"), trace).unwrap();
    }
}
