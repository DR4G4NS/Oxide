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
        economy::{accept_liquid, accept_logistics_item, effective_power_role, generators::Run},
        outbound::NOOP,
        wire::encode_block_snapshot,
        world::DynamicTile,
    },
};
use std::collections::HashMap;

#[test]
fn reactor_trace_checks_temperature_coolant_restart_and_failure_tick() {
    use crate::network::{buildings::base::set_liquid, economy::generators};
    let mut trace = vec![];
    let mut counts = [0; 5];
    let key = (16 << 16) | 16;
    for block in [323, 324] {
        let stats = block_stats(block);
        for n in 0..8 {
            let failure = n >= 6;
            counts[0] += 1;
            let mut w = erekir_test_world();
            w.floors.fill(33);
            let mut t = erekir_tile(key, block, 0);
            t.occupied = block_footprint(&w, key, block).unwrap();
            t.health = crate::game::content::block_health(block);
            trace.write_s(block).unwrap();
            let size = if block == 323 { 20 } else { 12 };
            for len in 0..size {
                assert!(load(&mut t, &vec![0; len], 1).is_err());
            }
            load(&mut t, &vec![0; size - 4], 0).unwrap();
            t.building_data = None;
            w.tiles.insert(key, t);
            let power = HashMap::new();
            let mut total = 0.;
            for tick in 1..=960 {
                counts[1] += 1;
                let dt = if n % 2 == 0 {
                    1.
                } else {
                    match tick % 9 {
                        1 => 0.25,
                        2 => 2.,
                        _ => 1.,
                    }
                };
                let enabled = failure || !(315..=331).contains(&tick);
                let cheat = n % 2 == 0 && !failure && (731..=792).contains(&tick);
                let drain = block == 324 && !failure && tick % 100 == 0;
                let heat = if failure {
                    150.
                } else {
                    match (tick + n * 7) % 313 {
                        0..=49 => 0.,
                        50..=105 => 15.,
                        106..=157 => 192.,
                        158..=210 => 73.5,
                        _ => 150.,
                    }
                };
                trace.write_f(dt).unwrap();
                for value in [enabled, cheat, drain] {
                    trace.write_bool(value).unwrap();
                }
                trace.write_f(heat).unwrap();
                {
                    let mut rules = w.wave_rules.write();
                    rules.team_rules.entry(1).or_default().cheat = cheat;
                    rules.reactor_explosions = n != 7;
                    rules.damage_explosions = false;
                }
                {
                    let mut live = w.tiles.get_mut(&key).unwrap();
                    live.enabled = enabled;
                    if drain {
                        set_liquid(&mut live, 4, 0.);
                    }
                }
                let supply = if block == 324 && matches!(tick, 1 | 375 | 680) {
                    11
                } else {
                    -1
                };
                trace.write_s(supply).unwrap();
                if supply >= 0 {
                    let number = (0..if n == 4 { 1 } else { 15 })
                        .filter(|_| accept_logistics_item(&w, key, supply))
                        .count();
                    trace.write_i(if n == 4 { 1 } else { 15 }).unwrap();
                    trace.write_i(number as i32).unwrap();
                }
                let offer = if block == 323 && failure {
                    0.
                } else if tick == 1 && !failure {
                    0.025
                } else if tick == 2 || tick % [42, 48, 64, 117, 135, 175, 20, 27][n] == 1 {
                    120.
                } else {
                    0.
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

                let tile = w.tiles.get(&key).unwrap().clone();
                generators::advance(&w, &NOOP, tile, dt, heat);
                let destroyed = w.tiles.get(&key).is_none_or(|t| t.block == 0);
                trace.write_bool(destroyed).unwrap();
                if destroyed {
                    assert!(failure, "unexpected failure {block} {n} {tick}");
                    {
                        let mut queue = w.game_state.extras.destruction.lock();
                        assert_eq!(queue.effects.len(), usize::from(n == 6));
                        queue.rand.set_seed(1111);
                    }
                    trace.write_bool(true).unwrap();
                    trace.write_bool(n == 6).unwrap();
                    let victim = (20 << 16) | 16;
                    let mut wall = erekir_tile(victim, 345, 0);
                    wall.health = 10.;
                    w.tiles.insert(victim, wall);
                    assert_eq!(
                        crate::network::combat::advance_destruction(&w, &NOOP, 1.),
                        n == 6
                    );
                    assert_eq!(w.tiles.get(&victim).unwrap().block == 0, n == 6);
                    if n == 6 {
                        assert!(!w.puddles.puddles.is_empty());
                        for x in 8..=24 {
                            for y in 8..=24 {
                                let pos = (x << 16) | y;
                                if let Some(p) = w.puddles.puddles.get(&pos) {
                                    trace.write_s(p.liquid).unwrap();
                                    trace.write_f(p.amount).unwrap();
                                    trace.write_f(p.accepting).unwrap();
                                } else {
                                    trace.write_s(-1).unwrap();
                                }
                            }
                        }
                        trace
                            .write_l(w.game_state.extras.destruction.lock().rand.next_long())
                            .unwrap();
                    } else {
                        assert!(w.puddles.puddles.is_empty());
                    }
                    counts[4] += 1;
                    assert_eq!(
                        tick,
                        match (block, n) {
                            (323, 6) => 181,
                            (323, 7) => 176,
                            (324, 6) => 240,
                            (324, 7) => 234,
                            _ => unreachable!(),
                        }
                    );
                    break;
                }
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
                write_production_sensors(&w, key, false, &mut trace);
                super::write_heat_sensor(&w, key, &mut trace);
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
                    assert_eq!(Run::get(&saved).unwrap().heat, run.heat);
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
            }

            if !failure {
                assert!(total > 0., "block {block} {n}");
            }
        }
    }
    assert_eq!(counts, [16, 12351, 100, 24, 4]);
    if let Ok(dir) = std::env::var("OXIDE_REACTOR_FIXTURES") {
        std::fs::write(format!("{dir}/reactors.bin"), trace).unwrap();
    }
}

#[test]
fn neoplasia_output_powers_the_flux_reactor_on_the_next_frame() {
    use crate::network::economy::heat::{erekir_heat_at, simulate_heat_network};
    let w = erekir_test_world();
    w.wave_rules.write().team_rules.entry(1).or_default().cheat = true;
    let hot = (11 << 16) | 16;
    let cold = (16 << 16) | 16;
    for (k, block) in [(hot, 324), (cold, 323)] {
        let mut tile = erekir_tile(k, block, 0);
        tile.occupied = block_footprint(&w, k, block).unwrap();
        for &pos in &tile.occupied {
            w.tile_footprint.insert(pos, k);
        }
        w.tiles.insert(k, tile);
    }
    let power = HashMap::new();
    let mut previous = 0.;
    for tick in 1..=168 {
        if tick == 60 {
            w.tiles.get_mut(&hot).unwrap().rotation = 1;
        }
        if tick == 85 {
            w.tiles.get_mut(&hot).unwrap().rotation = 0;
        }
        if tick == 115 {
            w.tiles.get_mut(&hot).unwrap().enabled = false;
        }
        simulate_heat_network(&w, 1., &power);
        let output = Run::get(&w.tiles.get(&hot).unwrap()).unwrap();
        let input = Run::get(&w.tiles.get(&cold).unwrap()).unwrap();
        assert_eq!(input.heat, erekir_heat_at(&w, cold));
        if (60..85).contains(&tick) {
            assert_eq!(input.heat, 0.);
        } else {
            assert!(input.heat > 0.);
            assert_eq!(input.heat, output.heat / 5. * 5.);
        }
        assert_eq!(input.production, previous / 150.);
        previous = input.heat;
    }
}
