use super::{erekir_test_world, erekir_tile, write_production_sensors};
use crate::{
    engine::save_io::{
        apply_msav_building_tail_revision as load, write_msav_building_chunk_for_version,
    },
    game::{content::block_stats, production::recipe},
    network::{
        buildings::{
            base::generator_state, construction::block_footprint,
            snapshot::encode_dynamic_tile_sync,
        },
        codec::{read_tcp_packet, Writes},
        economy::{
            accept_liquid, accept_logistics_item, effective_power_role, generators::Run,
            inventory_count, stored_liquid_amount,
        },
        simulation::power::simulate_generators,
        wire::encode_block_snapshot,
        world::DynamicTile,
    },
};
use std::collections::HashMap;

#[test]
fn generator_trace_compares_burn_filters_inputs_solar_and_thermal_state() {
    let mut trace = vec![];
    let mut counts = [0; 4];
    let key = (16 << 16) | 16;
    for block in [308, 309, 310, 311, 312, 313, 314, 320, 321, 322] {
        let stats = block_stats(block);
        for n in 0..6 {
            counts[0] += 1;
            let mut w = erekir_test_world();
            let mut t = erekir_tile(key, block, 0);
            t.occupied = block_footprint(&w, key, block).unwrap();
            trace.write_s(block).unwrap();
            for (index, &p) in t.occupied.iter().enumerate() {
                let floor = match block {
                    309 => [37, 38, 30, 1][(index + n) % 4],
                    320 if index >= n => 61,
                    _ => 1,
                };
                w.floors[(i32::from(p as i16) * w.width + (p >> 16)) as usize] = floor;
                trace.write_i(p).unwrap();
                trace.write_s(floor).unwrap();
            }
            let legacy = 0.75f32.to_be_bytes();
            assert!(load(&mut t, &legacy, 1).is_err());
            load(&mut t, &legacy, 0).unwrap();
            assert_eq!(generator_state(&t), Some((0.75, 0.)));
            t.building_data = None;
            w.tiles.insert(key, t);
            let power = HashMap::new();
            let mut total = 0.;
            let mut production = super::campaign::Production::start(&w);
            let seed = 704_503 + i64::from(block) * 6 + n as i64;
            w.game_state.extras.destruction.lock().rand.set_seed(seed);
            trace.write_l(seed).unwrap();
            for tick in 1..=960 {
                counts[1] += 1;
                let dt = if n == 2 && tick == 405 && matches!(block, 308 | 310) {
                    64.
                } else if n == 0 {
                    1.
                } else {
                    match tick % 9 {
                        1 => 0.25,
                        2 => 2.,
                        _ => 1.,
                    }
                };
                let boost = n >= 2 && stats.can_overdrive && (98..=112).contains(&(tick % 129));
                let enabled = !(315..=331).contains(&tick);
                let cheat = n % 2 == 0 && (731..=792).contains(&tick);
                let lighting = tick % 171 >= 53;
                let ambient = match tick % 311 {
                    0..=22 => 0.25,
                    90..=165 => 0.125,
                    _ => 0.,
                };
                let alpha = if n % 2 == 1 { 0.73 } else { 0.99 };
                let solar = if n >= 3 { 1.75 } else { 1. };
                trace.write_f(dt).unwrap();
                for value in [enabled, boost, cheat, lighting] {
                    trace.write_bool(value).unwrap();
                }
                for value in [ambient, alpha, solar] {
                    trace.write_f(value).unwrap();
                }
                {
                    let mut rules = w.wave_rules.write();
                    rules.team_rules.entry(1).or_default().cheat = cheat;
                    rules.lighting = lighting;
                    rules.ambient_light = Some([0., 0., 0., alpha]);
                    rules.solar_multiplier = solar;
                    for attr in ["heat", "steam", "light"] {
                        rules.attributes.insert(attr.into(), ambient);
                    }
                }
                {
                    let mut live = w.tiles.get_mut(&key).unwrap();
                    live.enabled = enabled;
                    if boost {
                        live.modifiers.apply_boost(1.75, 4.);
                    }
                    live.modifiers.update(dt);
                }
                let input = match block {
                    308 | 310 => [5, 13, 14, 15, 15, 5][n],
                    311 => 15,
                    312 => [7, 11, 20, 11, 20, 7][n],
                    _ => -1,
                };
                let supply = if stats.has_items {
                    match tick {
                        1 | 405 | 875 => input,
                        51 | 492 if n >= 3 => {
                            if block == 312 {
                                7
                            } else {
                                5
                            }
                        }
                        112 => 0,
                        _ => -1,
                    }
                } else {
                    -1
                };
                trace.write_s(supply).unwrap();
                if supply >= 0 {
                    let number = (0..if n == 5 { 12 } else { 1 })
                        .filter(|_| accept_logistics_item(&w, key, supply))
                        .count();
                    trace.write_i(if n == 5 { 12 } else { 1 }).unwrap();
                    trace.write_i(number as i32).unwrap();
                    if supply == 0 {
                        assert_eq!(number, 0);
                    }
                }
                let offer = match tick {
                    1 => 0.025,
                    2 | 132 | 405 | 488 | 625 | 860 => 120.,
                    _ => 0.,
                };
                trace.write_f(offer).unwrap();
                if offer > 0. {
                    for &(id, _) in recipe(block).map_or(&[][..], |r| r.liquids.as_slice()) {
                        trace.write_s(id).unwrap();
                        trace.write_f(accept_liquid(&w, key, id, offer)).unwrap();
                    }
                    trace.write_s(-1).unwrap();
                }
                *w.game_state.simulation_time.write() += dt;
                simulate_generators(&w, dt);
                let (a, b) = w.game_state.extras.destruction.lock().rand.state();
                trace.write_l(a as i64).unwrap();
                trace.write_l(b as i64).unwrap();
                let mut current = w.tiles.get(&key).unwrap().clone();
                let run = Run::get(&current).unwrap();
                let output = if enabled {
                    stats.power_production * run.production
                } else {
                    0.
                };
                total += output;
                assert_eq!(
                    effective_power_role(&w, &current, dt).unwrap().production,
                    output * current.modifiers.time_scale
                );
                trace.write_f(output).unwrap();
                trace.write_f(run.warmup).unwrap();
                trace
                    .write_bool(super::super::strategic::active(&w, &current))
                    .unwrap();
                write_production_sensors(&w, key, false, &mut trace);
                let mut body = vec![];
                encode_dynamic_tile_sync(&mut body, &current, &power, Some(&w)).unwrap();
                trace.write_s(body.len() as i16).unwrap();
                trace.extend_from_slice(&body);
                if tick % 120 == 0 {
                    counts[2] += 1;
                    let packet = encode_block_snapshot(&w, &current, &power)
                        .unwrap()
                        .unwrap();
                    assert_eq!(&read_tcp_packet(packet.as_slice()).unwrap()[11..], body);
                    let chunk = write_msav_building_chunk_for_version(&current, 13).unwrap();
                    assert_eq!(&chunk[5..], body);
                    assert_eq!(chunk[4], 1);
                    current = serde_json::from_slice::<DynamicTile>(
                        &serde_json::to_vec(&current).unwrap(),
                    )
                    .unwrap();
                    assert!(current.valid_building_data());
                    let saved = super::production_reload(block, &chunk);
                    assert_eq!(generator_state(&saved), Some((run.production, run.time)));
                    // LiquidModule.read selects its largest retained stack.
                    current.stored_liquid = saved.stored_liquid;
                    current.liquid_amount = saved.liquid_amount;
                    if tick % 480 == 0 {
                        counts[3] += 1;
                        current = DynamicTile {
                            position: key,
                            occupied: current.occupied,
                            ..saved
                        };
                    }
                    w.tiles.insert(key, current);
                }
                production.record(&w, &mut trace);
            }
            let t = w.tiles.get(&key).unwrap();
            if n == 2 && matches!(block, 308 | 310) {
                assert!(t.health < crate::game::content::block_health(block));
            }
            assert!(total > 0., "block {block}, scenario {n}");
            if stats.has_items {
                assert_eq!(inventory_count(&t.inventory, 0), 0);
            }
            if matches!(block, 320 | 322) {
                assert!(stored_liquid_amount(&t, 0) > 0.);
            }
        }
    }
    assert_eq!(counts, [60, 57600, 480, 120]);
    if let Ok(dir) = std::env::var("OXIDE_GENERATOR_FIXTURES") {
        std::fs::write(format!("{dir}/generators.bin"), trace).unwrap();
    }
}
