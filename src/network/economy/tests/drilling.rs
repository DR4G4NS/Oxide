use super::{erekir_test_world, erekir_tile, production_reload, write_production_sensors};
use crate::{
    engine::save_io::{
        apply_msav_building_tail_revision as load, write_msav_building_chunk_for_version,
    },
    game::{content::block_stats, production::recipe},
    logic::{LAccess, LObject, LVar, SensorValue, WorldView},
    network::{
        buildings::{construction::block_footprint, snapshot::encode_dynamic_tile_sync},
        codec::{read_tcp_packet, Writes},
        economy::{accept_liquid, accept_logistics_item, drilling, inventory_total},
        outbound::NOOP,
        wire::encode_block_snapshot,
        world::{DynamicTile, DynamicWorld},
    },
};
use std::collections::HashMap;

fn terrain(w: &mut DynamicWorld, t: &DynamicTile, n: usize, trace: &mut Vec<u8>) {
    let mut cells = vec![];
    if drilling::floor(t.block) {
        for (j, &k) in t.occupied.iter().enumerate() {
            let (floor, overlay) = match n {
                0 => (33, 167),
                1 if j % 2 == 0 => (33, 167),
                1 => (33, 168),
                2 if j > 0 => (39, 0),
                2 => (33, 168),
                3 | 6 => (33, if t.block >= 337 { 173 } else { 170 }),
                4 => (33, 172),
                5 => (33, 0),
                _ => (33, [167, 168, 171, 172, 173, 174][j % 6]),
            };
            cells.push((k, floor, overlay, 0));
        }
    } else {
        let size = i32::from(block_stats(t.block).size);
        let corner = 16 - (size - 1) / 2;
        for j in 0..size {
            let distance = if t.block <= 334 {
                0
            } else {
                [0, 2, 0, 3, 0, 6, 0, 1][n]
            };
            let (x, y) = match t.rotation {
                0 => (corner + size + distance, corner + j),
                1 => (corner + j, corner + size + distance),
                2 => (corner - 1 - distance, corner + j),
                _ => (corner + j, corner - 1 - distance),
            };
            let wall = if matches!(t.block, 333 | 334) {
                [80, 86, 88, 90, 92][(n + j as usize) % 5]
            } else {
                92
            };
            let ore = if t.block <= 334 {
                0
            } else {
                match n {
                    0 => 177,
                    1 | 7 => {
                        if j == 0 {
                            177
                        } else {
                            179
                        }
                    }
                    2 => 176,
                    3 | 6 => 179,
                    _ => 0,
                }
            };
            cells.push(((x << 16) | y, 33, ore, if n == 5 { 0 } else { wall }));
        }
    }
    trace.write_s(cells.len() as i16).unwrap();
    for (k, floor, overlay, block) in cells {
        let i = (i32::from(k as i16) * w.width + (k >> 16)) as usize;
        w.floors[i] = floor;
        w.overlays[i] = overlay;
        w.base_blocks[i] = block;
        trace.write_i(k).unwrap();
        for q in [floor, overlay, block] {
            trace.write_s(q).unwrap();
        }
    }
}

fn readings(w: &DynamicWorld, k: i32, trace: &mut Vec<u8>) {
    let view = WorldView {
        world: w,
        processor_pos: 0,
        out: &NOOP,
    };
    let target = LVar::new_obj("drill", LObject::Building(k));
    let t = w.tiles.get(&k).unwrap().clone();
    trace
        .write_bool(super::super::strategic::active(w, &t))
        .unwrap();
    write_production_sensors(w, k, false, trace);
    let first = match view.sensor(&target, LAccess::FirstItem) {
        SensorValue::Obj(LObject::Item(id)) => id,
        _ => -1,
    };
    trace.write_s(first).unwrap();
    for access in [LAccess::Progress, LAccess::TotalItems] {
        trace
            .write_f(match view.sensor(&target, access) {
                SensorValue::Num(value) => value as f32,
                _ => f32::NAN,
            })
            .unwrap();
    }
}

#[test]
fn drill_trace_checks_mixed_ore_batches_wall_lanes_and_consumer_state() {
    let key = (16 << 16) | 16;
    let mut counts = [0; 5];
    let mut trace = vec![];
    let power = HashMap::new();
    for block in [325, 326, 327, 328, 333, 334, 335, 336, 337, 338] {
        let stats = block_stats(block);
        let r = recipe(block).unwrap();
        for n in 0..8 {
            counts[0] += 1;
            let mut w = erekir_test_world();
            w.floors.fill(33);
            let rotation = if drilling::floor(block) || n == 6 {
                0
            } else {
                n as u8 % 4
            };
            let mut t = erekir_tile(key, block, rotation);
            t.health = crate::game::content::block_health(block);
            t.occupied = block_footprint(&w, key, block).unwrap();
            if !matches!(block, 333 | 334) {
                for len in 0..8 {
                    assert!(load(&mut t, &vec![0; len], 1).is_err());
                }
                t.production_progress = 4.;
                t.transport_progress = 1.;
                for (progress, warmup) in [
                    (f32::NAN, 0.0f32),
                    (-1., 0.),
                    (0., f32::INFINITY),
                    (1., -1.),
                ] {
                    let invalid = [progress.to_be_bytes(), warmup.to_be_bytes()].concat();
                    assert!(load(&mut t, &invalid, 1).is_err());
                    assert_eq!((t.production_progress, t.transport_progress), (4., 1.));
                }
                if matches!(block, 335 | 336) {
                    assert!(load(
                        &mut t,
                        &[0.0f32.to_be_bytes(), 1.01f32.to_be_bytes()].concat(),
                        1
                    )
                    .is_err());
                }
                load(&mut t, &[], 0).unwrap();
                assert_eq!((t.production_progress, t.transport_progress), (0., 0.));
            }
            trace.write_s(block).unwrap();
            trace.write_b(rotation).unwrap();
            terrain(&mut w, &t, n, &mut trace);
            if matches!(block, 325..=328) && matches!(n, 0 | 1 | 7) {
                super::rebuilt::rebuild(&mut w, t);
            } else {
                w.tiles.insert(key, t);
            }
            let output = if n >= 6 {
                ((16 - (i32::from(stats.size) - 1) / 2 - 2) << 16) | 16
            } else {
                -1
            };
            trace.write_i(output).unwrap();
            if output >= 0 {
                let mut sink = erekir_tile(output, 345, 0);
                sink.occupied = block_footprint(&w, output, 345).unwrap();
                w.tiles.insert(output, sink);
            }
            let mut production = super::campaign::Production::start(&w);
            let seed = 135_277 + i64::from(block) * 8 + n as i64;
            w.game_state.extras.destruction.lock().rand.set_seed(seed);
            trace.write_l(seed).unwrap();
            for tick in 1..=960 {
                counts[1] += 1;
                let dt = if n == 3 && tick == 150 {
                    250.
                } else if n % 2 == 0 {
                    1.
                } else {
                    match tick % 7 {
                        0 => 0.25,
                        2 => 2.,
                        _ => 1.,
                    }
                };
                let status = if n == 1 || n == 7 {
                    match tick % 110 {
                        20..=39 => 0.375,
                        75..=82 => 0.,
                        _ => 1.,
                    }
                } else {
                    1.
                };
                let enabled = !(350..=369).contains(&tick);
                let boost = stats.can_overdrive && n >= 3 && (10..=30).contains(&(tick % 90));
                let cheat = n % 2 == 1 && (560..=629).contains(&tick);
                for v in [dt, status] {
                    trace.write_f(v).unwrap();
                }
                for v in [enabled, boost, cheat] {
                    trace.write_bool(v).unwrap();
                }
                *w.game_state.simulation_time.write() += dt;
                w.wave_rules.write().team_rules.entry(1).or_default().cheat = cheat;
                {
                    let mut live = w.tiles.get_mut(&key).unwrap();
                    live.enabled = enabled;
                    if boost {
                        live.modifiers.apply_boost(1.75, 4.);
                    }
                    live.modifiers.update(dt);
                }
                let add = block == 334 && n != 0 && matches!(tick, 1 | 428 | 689);
                trace.write_bool(add).unwrap();
                if add {
                    let accepted = (0..7).filter(|_| accept_logistics_item(&w, key, 3)).count();
                    trace.write_i(accepted as i32).unwrap();
                }
                let offer = if tick == 1 {
                    0.005
                } else if matches!(tick, 2 | 193 | 430 | 670 | 851) {
                    150.
                } else {
                    0.
                };
                if offer > 0. {
                    for &(id, _) in r.liquids.iter().chain(r.optional.iter().filter(|_| n != 0)) {
                        trace.write_s(id).unwrap();
                        trace.write_f(offer).unwrap();
                        trace.write_f(accept_liquid(&w, key, id, offer)).unwrap();
                    }
                }
                trace.write_s(-1).unwrap();
                let t = w.tiles.get(&key).unwrap().clone();
                drilling::advance(&w, t, dt, status);
                let (a, b) = w.game_state.extras.destruction.lock().rand.state();
                trace.write_l(a as i64).unwrap();
                trace.write_l(b as i64).unwrap();
                let mut t = w.tiles.get(&key).unwrap().clone();
                if output >= 0 {
                    let sink = w.tiles.get(&output).unwrap();
                    trace.write_i(inventory_total(&sink.inventory)).unwrap();
                    if tick == 960 {
                        counts[4] += inventory_total(&sink.inventory);
                    }
                }
                let (progress, warmup) = if matches!(block, 335 | 336) {
                    (t.transport_progress, t.production_progress)
                } else {
                    (t.production_progress, t.transport_progress)
                };
                trace.write_f(progress).unwrap();
                trace.write_f(warmup).unwrap();
                readings(&w, key, &mut trace);
                let mut body = vec![];
                encode_dynamic_tile_sync(&mut body, &t, &power, Some(&w)).unwrap();
                trace.write_s(body.len() as i16).unwrap();
                trace.extend_from_slice(&body);
                if tick % 120 == 0 {
                    counts[2] += 1;
                    let packet = encode_block_snapshot(&w, &t, &power).unwrap().unwrap();
                    assert_eq!(&read_tcp_packet(packet.as_slice()).unwrap()[11..], body);
                    let chunk = write_msav_building_chunk_for_version(&t, 13).unwrap();
                    assert_eq!(&chunk[5..], body);
                    assert_eq!(chunk[4], u8::from(!matches!(block, 333 | 334)));
                    t = serde_json::from_slice::<DynamicTile>(&serde_json::to_vec(&t).unwrap())
                        .unwrap();
                    assert!(t.valid_building_data());
                    let loaded = production_reload(block, &chunk);
                    if !matches!(block, 333 | 334) {
                        assert_eq!(loaded.production_progress, t.production_progress);
                        assert_eq!(loaded.transport_progress, t.transport_progress);
                    }
                    t.stored_liquid = loaded.stored_liquid;
                    t.liquid_amount = loaded.liquid_amount;
                    if tick == 480 {
                        counts[3] += 1;
                        t = DynamicTile {
                            position: key,
                            occupied: t.occupied,
                            ..loaded
                        };
                    }
                    w.tiles.insert(key, t);
                }
                production.record(&w, &mut trace);
            }
        }
    }
    assert_eq!(counts, [80, 76800, 640, 80, 1224]);
    if let Ok(dir) = std::env::var("OXIDE_DRILL_FIXTURES") {
        std::fs::write(format!("{dir}/drills.bin"), trace).unwrap();
    }
}

#[test]
fn large_drill_progress_keeps_the_full_batch_without_unbounded_routing() {
    let key = (16 << 16) | 16;
    let mut w = erekir_test_world();
    let mut t = erekir_tile(key, 325, 0);
    t.occupied = block_footprint(&w, key, t.block).unwrap();
    terrain(&mut w, &t, 0, &mut vec![]);
    t.production_progress = 650. * 5000.;
    w.tiles.insert(key, t.clone());
    assert!(drilling::advance(&w, t, 1., 1.));
    let live = w.tiles.get(&key).unwrap();
    assert_eq!((live.stored_item, live.stored_amount), (0, 5000));
    assert!(live.inventory.is_empty());
    assert!(live.production_progress < 650.);
}

#[test]
fn drill_power_matches_idle_empty_boosted_disabled_and_battery_graphs() {
    use crate::network::economy::power::{effective_power_role, update_power_network};
    let mut trace = vec![];
    let mut cases = 0;
    for block in [327, 328] {
        for variant in 0..120 {
            let mode = variant % 5;
            let scale = if variant / 5 % 2 == 0 { 1. } else { 1.75 };
            let dt = if variant / 10 % 2 == 0 { 1. } else { 0.5 };
            let solar = variant / 20 % 2 != 0;
            let battery = variant / 40;
            let mut world = erekir_test_world();
            world.floors.fill(33);
            if mode != 1 {
                world.overlays.fill(167);
            }
            let pos = (16 << 16) | 16;
            let mut drill = erekir_tile(pos, block, 0);
            let stats = block_stats(block);
            drill.occupied = block_footprint(&world, pos, block).unwrap();
            drill.enabled = mode != 3;
            drill.modifiers.time_scale = scale;
            if mode == 2 {
                drill.stored_amount = stats.item_capacity;
                drill.stored_item = 0;
            }
            world
                .wave_rules
                .write()
                .team_rules
                .entry(1)
                .or_default()
                .cheat = mode == 4;
            let demand = effective_power_role(&world, &drill, dt).unwrap().demand * (dt * scale);
            if mode == 0 {
                assert!(demand > 0.);
            }
            if (1..=3).contains(&mode) {
                assert_eq!(demand, 0.);
            }
            world.tiles.insert(pos, drill);
            let left = ((15 - (i32::from(stats.size) - 1) / 2) << 16) | 16;
            let right = ((17 + i32::from(stats.size) / 2) << 16) | 16;
            if solar {
                let mut panel = erekir_tile(left, 313, 0);
                panel.occupied = vec![left];
                world.tiles.insert(left, panel);
            }
            if battery != 0 {
                let mut cell = erekir_tile(right, 306, 0);
                cell.occupied = vec![right];
                if battery == 2 {
                    cell.power_stored = 1375.;
                }
                world.tiles.insert(right, cell);
            }
            let status = update_power_network(&world, dt);
            let energy = world
                .tiles
                .get(&right)
                .map_or(-1., |cell| cell.power_stored);
            trace.write_s(block).unwrap();
            trace.write_b(mode as u8).unwrap();
            trace.write_f(scale).unwrap();
            trace.write_f(dt).unwrap();
            trace.write_bool(solar).unwrap();
            trace.write_b(battery as u8).unwrap();
            trace.write_f(demand).unwrap();
            trace.write_f(status[&pos]).unwrap();
            trace.write_f(energy).unwrap();
            cases += 1;
        }
    }
    assert_eq!(cases, 240);
    if let Ok(dir) = std::env::var("OXIDE_DRILL_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("drill-power.bin"), trace).unwrap();
    }
}
