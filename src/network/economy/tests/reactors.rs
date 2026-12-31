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
    for block in [315, 316, 323, 324] {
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
            let seed = 781_889 + i64::from(block) * 8 + n as i64;
            w.game_state.extras.destruction.lock().rand.set_seed(seed);
            trace.write_l(seed).unwrap();
            for tick in 1..=960 {
                counts[1] += 1;
                let dt = if block == 315 && n == 3 && tick == 387 {
                    830.
                } else if n % 2 == 0 {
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
                let status = if block == 316 {
                    match tick % 253 {
                        10..=18 if !failure => 0.5,
                        75..=91 if !failure => 0.,
                        130..=138 if !failure => 0.996,
                        _ => 1.,
                    }
                } else {
                    0.
                };
                let boost = block <= 316
                    && stats.can_overdrive
                    && !failure
                    && n >= 2
                    && (10..=44).contains(&(tick % 133));
                let shot = block == 316 && failure && tick == if n == 6 { 433 } else { 150 };
                trace.write_f(dt).unwrap();
                for value in [enabled, cheat, drain] {
                    trace.write_bool(value).unwrap();
                }
                trace.write_f(heat).unwrap();
                trace.write_f(status).unwrap();
                trace.write_bool(boost).unwrap();
                trace.write_bool(shot).unwrap();
                {
                    let mut rules = w.wave_rules.write();
                    rules.team_rules.entry(1).or_default().cheat = cheat;
                    rules.reactor_explosions = n != 7;
                    rules.damage_explosions = false;
                }
                {
                    let mut live = w.tiles.get_mut(&key).unwrap();
                    live.enabled = enabled;
                    if boost {
                        live.modifiers.apply_boost(1.75, 4.);
                    }
                    live.modifiers.update(dt);
                    if drain {
                        set_liquid(&mut live, 4, 0.);
                    }
                }
                let supply = if block != 323 && matches!(tick, 1 | 375 | 680) {
                    recipe(block).unwrap().items[0].0
                } else {
                    -1
                };
                trace.write_s(supply).unwrap();
                if supply >= 0 {
                    let number = (0..if n == 4 { 1 } else { 31 })
                        .filter(|_| accept_logistics_item(&w, key, supply))
                        .count();
                    trace.write_i(if n == 4 { 1 } else { 31 }).unwrap();
                    trace.write_i(number as i32).unwrap();
                }
                let offer = if matches!(block, 315 | 323) && failure {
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
                if block <= 316 {
                    let (_, melted) =
                        crate::network::buildings::reactor::advance(&w, tile, dt, status);
                    if melted || shot {
                        crate::network::combat::enemy::damage_building(&w, key, f32::MAX);
                    }
                } else {
                    generators::advance(&w, &NOOP, tile, dt, heat);
                }
                let destroyed = w.tiles.get(&key).is_none_or(|t| t.block == 0);
                trace.write_bool(destroyed).unwrap();
                if destroyed {
                    assert!(failure, "unexpected failure {block} {n} {tick}");
                    {
                        let mut queue = w.game_state.extras.destruction.lock();
                        assert_eq!(queue.effects.len(), usize::from(n == 6));
                        queue.rand.set_seed(1111);
                    }
                    trace.write_bool(block != 316 || n == 6).unwrap();
                    trace.write_bool(n == 6).unwrap();
                    let victim = (20 << 16) | 16;
                    let mut wall = erekir_tile(victim, 345, 0);
                    wall.health = 10.;
                    w.tiles.insert(victim, wall);
                    crate::network::combat::checkpoint::replay::interrupt(&w);
                    assert_eq!(
                        crate::network::combat::advance_destruction(&w, &NOOP, 1.),
                        n == 6
                    );
                    assert_eq!(w.tiles.get(&victim).unwrap().block == 0, n == 6);
                    if n == 6 {
                        assert_eq!(w.puddles.puddles.is_empty(), block <= 316);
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
                        if block == 315 {
                            assert!(!w.projectiles.is_empty());
                            trace.write_i(w.projectiles.len() as i32).unwrap();
                            for step in 0..48 {
                                if matches!(step, 0 | 5 | 22 | 39) {
                                    crate::network::combat::checkpoint::replay::interrupt(&w);
                                }
                                crate::network::combat::advance_destruction(&w, &NOOP, 1.);
                                let positions: Vec<_> = w
                                    .puddles
                                    .fire_snapshot()
                                    .into_iter()
                                    .filter_map(|(pos, _)| {
                                        ((pos >> 16) < 32 && (pos & 65535) < 32).then_some(pos)
                                    })
                                    .collect();
                                trace.write_i(positions.len() as i32).unwrap();
                                for pos in positions {
                                    trace.write_i(pos).unwrap();
                                }
                            }
                            assert!(!w.puddles.fires.is_empty());
                        }
                    } else {
                        assert!(w.puddles.puddles.is_empty());
                    }
                    counts[4] += 1;
                    assert_eq!(
                        tick,
                        match (block, n) {
                            (315, 6) => 209,
                            (315, 7) => 203,
                            (316, 6) => 433,
                            (316, 7) => 150,
                            (323, 6) => 181,
                            (323, 7) => 176,
                            (324, 6) => 240,
                            (324, 7) => 234,
                            _ => unreachable!(),
                        }
                    );
                    break;
                }
                let (s0, s1) = w.game_state.extras.destruction.lock().rand.state();
                trace.write_l(s0 as i64).unwrap();
                trace.write_l(s1 as i64).unwrap();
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
                if block == 315 {
                    trace.write_f(run.heat_output).unwrap();
                }
                trace
                    .write_bool(super::super::strategic::active(&w, &current))
                    .unwrap();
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
    assert_eq!(counts, [32, 24866, 202, 48, 8]);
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

#[test]
fn reserved_impact_fuel_from_previous_json_returns_once_at_its_original_deadline() {
    use crate::network::{buildings::reactor, economy::inventory_count};
    let w = erekir_test_world();
    let key = (9 << 16) | 12;
    let mut t = erekir_tile(key, 316, 0);
    t.stored_item = 14;
    t.production_progress = 5.;
    t.stored_liquid = 3;
    t.liquid_amount = 30.;
    t.output_liquid_amount = 0.2;
    w.tiles.insert(key, t);
    for tick in 1..=6 {
        *w.game_state.simulation_time.write() = tick as f32;
        let snapshot = w.tiles.get(&key).unwrap().clone();
        let tile =
            serde_json::from_slice::<DynamicTile>(&serde_json::to_vec(&snapshot).unwrap()).unwrap();
        assert!(tile.valid_building_data());
        reactor::advance(&w, tile, 1., 1.);
        let current = w.tiles.get(&key).unwrap();
        assert_eq!(inventory_count(&current.inventory, 14), i32::from(tick < 5));
        assert_eq!(current.liquid_amount, 30. - 0.25 * tick.min(5) as f32);
        assert_eq!(current.stored_item, -1);
        if tick == 5 {
            assert_eq!(current.production_progress, 0.);
            assert_eq!(Run::get(&current).unwrap().efficiency, 1.);
        }
    }
}

#[test]
fn thorium_transmits_ramped_heat_separately_from_temperature() {
    use crate::network::{
        buildings::reactor,
        economy::heat::{erekir_heat_at, sense},
    };
    let w = erekir_test_world();
    let (hot, cold) = ((10 << 16) | 16, (14 << 16) | 16);
    let mut tile = erekir_tile(hot, 315, 0);
    tile.inventory = vec![(7, 30)];
    tile.output_liquid_amount = 0.6;
    w.tiles.insert(hot, tile.clone());
    w.tiles.insert(cold, erekir_tile(cold, 323, 0));
    reactor::advance(&w, tile, 1., 0.);
    let hot_tile = w.tiles.get(&hot).unwrap().clone();
    assert_eq!(sense(&hot_tile), 0.605);
    assert_eq!(erekir_heat_at(&w, cold), 1.);
    let mut disabled = hot_tile;
    disabled.enabled = false;
    w.tiles.get_mut(&hot).unwrap().enabled = false;
    reactor::advance(&w, disabled, 1., 0.);
    assert_eq!(erekir_heat_at(&w, cold), 0.);
    assert!(sense(&w.tiles.get(&hot).unwrap()) > 0.6);
}
