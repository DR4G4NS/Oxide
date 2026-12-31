//! A patient crosses the boundary of three stations. The state
//! available to mlog depends on when the processor was built.
use super::*;
use crate::network::{
    buildings::{activity, base, block_footprint, placement::after_placement},
    economy::stored_liquid_amount,
    outbound::NOOP,
};
use std::collections::HashMap;

const PROGRAM: &str = "getblock building point 10 15
getblock building turret 12 10
getblock building aura 14 15
getblock building charge 17 13
sensor beam point @efficiency
sensor cooled turret @efficiency
sensor radiant aura @efficiency
sensor wave charge @efficiency
sensor gas aura @ozone
sensor supply charge @cyanogen
end";
const POS: [i32; 5] = [
    (10 << 16) | 15,
    (12 << 16) | 10,
    (14 << 16) | 15,
    (17 << 16) | 13,
    (19 << 16) | 15,
];

#[test]
fn repair_targets_and_shockwave_charging_share_the_processor_clock() {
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
            let world = logic_test_world("station turns");
            world
                .game_state
                .extras
                .destruction
                .lock()
                .rand
                .set_seed(641);

            for (seq, &i) in order.iter().enumerate() {
                let position = POS[i];
                let block = [384, 385, 397, 254, 443][i];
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

            let chassis = crate::game::unit_types::unit_stats(0).unwrap();
            world.enemies.insert(
                700,
                crate::network::world::EnemyUnit {
                    id: 700,
                    entity_class: chassis.entity_class,
                    team: 1,
                    unit_type: 0,
                    health: chassis.health,
                    status_effect: -1,
                    ..Default::default()
                },
            );
            world.register_unit_group(700);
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
                            1 => base::set_liquid(&mut t, 0, 20.),
                            2 => base::set_liquid(&mut t, 7, 6.),
                            3 => base::set_liquid(&mut t, 10, 2.),
                            _ => {}
                        }
                    }
                    if tick == 53 {
                        t.modifiers.apply_slowdown(0.5, 35.25);
                    }
                    trace.write_f(supply).unwrap();
                    trace.write_bool(t.enabled).unwrap();
                }

                let x = if (85..144).contains(&tick) {
                    228.
                } else {
                    120.
                };
                {
                    let mut u = world.enemies.get_mut(&700).unwrap();
                    u.x = x;
                    u.y = 112.;
                    u.health = 12.;
                }
                trace.write_f(x).unwrap();
                activity::simulate_active_buildings(&world, &NOOP, dt, &power);
                {
                    let state = world.logic_executors.get(&POS[4]).unwrap();
                    for (i, name) in ["beam", "cooled", "radiant", "wave", "gas", "supply"]
                        .iter()
                        .enumerate()
                    {
                        let n = var_num(&state, name) as f32;
                        trace.write_f(n).unwrap();
                        if i < 4 {
                            totals[i] += i32::from(n > 0.);
                        }
                    }
                }
                trace
                    .write_f(world.enemies.get(&700).unwrap().health)
                    .unwrap();
                for (i, &pos) in POS.iter().take(4).enumerate() {
                    let t = world.tiles.get(&pos).unwrap();
                    trace.write_bool(t.modifiers.power_ready.unwrap()).unwrap();
                    trace
                        .write_f(if i == 3 {
                            crate::network::combat::shockwave::efficiency(&t)
                        } else {
                            crate::network::economy::stations::efficiency(&t)
                        })
                        .unwrap();
                    if i != 0 {
                        trace
                            .write_f(stored_liquid_amount(&t, [0, 0, 7, 10][i]))
                            .unwrap();
                    }
                    if i == 3 {
                        trace.write_f(t.production_progress).unwrap();
                    }
                }
            }
        }
    }
    assert_eq!(totals, [1929, 2835, 2790, 531]);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("station-turns.bin"), trace).unwrap();
    }
}
