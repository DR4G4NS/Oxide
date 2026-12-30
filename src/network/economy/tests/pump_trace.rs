use super::{erekir_test_world, erekir_tile};
use crate::{
    engine::save_io::write_msav_building_chunk_for_version,
    game::content::block_stats,
    network::{
        buildings::{
            base::set_liquid, construction::block_footprint, data::BuildingData,
            snapshot::encode_dynamic_tile_sync,
        },
        codec::{read_tcp_packet, Writes},
        economy::{
            accept_liquid, accept_logistics_item, inventory_count, simulate_liquids,
            stored_liquid_amount,
        },
        outbound::NOOP,
        wire::encode_block_snapshot,
        world::DynamicTile,
    },
};
use std::collections::HashMap;
const KEY: i32 = (16 << 16) | 16;

#[test]
fn pumping_tracks_fuel_terrain_power_capacity_and_item_clock_across_snapshots() {
    let mut data = Vec::new();
    let mut counters = [0; 3];
    for block in [283, 284, 285, 295, 329, 331] {
        for pattern in 0..10 {
            let mut w = erekir_test_world();
            let mut tile = erekir_tile(KEY, block, 0);
            tile.occupied = block_footprint(&w, KEY, block).unwrap();
            data.write_s(block).unwrap();
            let ground = match block {
                329 => [33, 35, 37, 38, 42, 44, 22, 21, 42, 35],
                331 => [39, 40, 33, 28, 39, 40, 40, 39, 39, 40],
                _ => [21, 22, 23, 24, 28, 29, 30, 59, 33, 21],
            };
            let mut drop = block_stats(block).pump_liquid;
            for (i, &p) in tile.occupied.iter().enumerate() {
                let floor = if pattern == 9 && i % 3 == 1 {
                    33
                } else {
                    ground[pattern]
                };
                let id = block_stats(floor).liquid_drop;
                if drop == -2 && id >= 0 {
                    drop = id;
                }
                let x = p >> 16;
                let y = i32::from(p as i16);
                w.floors[(y * w.width + x) as usize] = floor;
                data.write_i(p).unwrap();
                data.write_s(floor).unwrap();
            }
            let fuel = match block {
                295 => 8,
                331 => 0,
                _ => -1,
            };
            w.tiles.insert(KEY, tile);
            let mut production = super::campaign::Production::start(&w);
            let seed = 829_053 + i64::from(block) * 10 + pattern as i64;
            w.game_state.extras.destruction.lock().rand.set_seed(seed);
            data.write_l(seed).unwrap();
            for tick in 1..=540 {
                let dt = match tick % 11 {
                    1 => 0.5,
                    3 => 1.25,
                    _ => 1.,
                };
                let power = match tick % 211 {
                    44..=59 => 0.,
                    110..=150 => 0.375,
                    _ => 1.,
                };
                let power = HashMap::from([(KEY, power)]);
                let enabled = !(72..=89).contains(&(tick % 147));
                let boosted = (160..=178).contains(&(tick % 211));
                let cheat = (470..=491).contains(&tick);
                let ambient = if (255..=367).contains(&tick) {
                    0.125
                } else {
                    0.
                };
                {
                    let mut rules = w.wave_rules.write();
                    rules.team_rules.entry(1).or_default().cheat = cheat;
                    rules.attributes.insert("water".into(), ambient);
                    rules.attributes.insert("oil".into(), ambient);
                }
                let input = if fuel < 0 {
                    0.
                } else {
                    match tick {
                        11 => 0.0625,
                        17 => 1.5,
                        92 => 3.75,
                        151 | 317 | 428 => 32.,
                        _ => 0.,
                    }
                };
                let deliver =
                    block == 331 && (tick == 6 || tick == 102 || tick == 200 || tick == 390);
                let drain = if tick % 111 == 0 {
                    80.
                } else if tick > 250 && tick % 13 == 0 {
                    4.25
                } else {
                    0.
                };
                {
                    let mut t = w.tiles.get_mut(&KEY).unwrap();
                    t.enabled = enabled;
                    if boosted {
                        t.modifiers.apply_boost(1.75, 4.);
                    }
                    t.modifiers.update(dt);
                    if drain > 0. && drop >= 0 {
                        let n = stored_liquid_amount(&t, drop);
                        set_liquid(&mut t, drop, (n - drain).max(0.));
                    }
                }
                if deliver {
                    assert!(accept_logistics_item(&w, KEY, 4));
                }
                let accepted = if input > 0. {
                    accept_liquid(&w, KEY, fuel, input)
                } else {
                    0.
                };
                simulate_liquids(&w, &NOOP, dt, &power);
                let t = w.tiles.get(&KEY).unwrap().clone();
                let Some(BuildingData::Pump {
                    efficiency,
                    warmup,
                    accumulator,
                }) = t.building_data.as_deref()
                else {
                    panic!("missing pump state")
                };
                for v in [dt, power[&KEY], ambient, input, accepted, drain] {
                    data.write_f(v).unwrap();
                }
                for v in [enabled, boosted, cheat, deliver] {
                    data.write_bool(v).unwrap();
                }
                let (a, b) = w.game_state.extras.destruction.lock().rand.state();
                data.write_l(a as i64).unwrap();
                data.write_l(b as i64).unwrap();
                for v in [
                    *efficiency,
                    *warmup,
                    *accumulator,
                    stored_liquid_amount(&t, drop),
                    stored_liquid_amount(&t, fuel),
                ] {
                    data.write_f(v).unwrap();
                }
                data.write_i(inventory_count(&t.inventory, 4)).unwrap();
                super::write_production_sensors(&w, KEY, false, &mut data);
                let mut body = vec![];
                encode_dynamic_tile_sync(&mut body, &t, &power, Some(&w)).unwrap();
                if tick % 90 == 0 {
                    let frame = encode_block_snapshot(&w, &t, &power).unwrap().unwrap();
                    assert_eq!(&read_tcp_packet(frame.as_slice()).unwrap()[11..], body);
                    let chunk = write_msav_building_chunk_for_version(&t, 13).unwrap();
                    assert_eq!(&chunk[5..], body);
                    let copy: DynamicTile =
                        serde_json::from_slice(&serde_json::to_vec(&t).unwrap()).unwrap();
                    assert!(copy.valid_building_data());
                    w.tiles.insert(KEY, copy);
                    counters[2] += 1;
                }
                data.write_s(body.len() as i16).unwrap();
                data.extend(body);
                counters[1] += 1;
                production.record(&w, &mut data);
            }
            counters[0] += 1;
        }
    }
    assert_eq!(counters, [60, 32400, 360]);
    if let Ok(dir) = std::env::var("OXIDE_PUMP_FIXTURES") {
        std::fs::write(format!("{dir}/pumps.bin"), data).unwrap();
    }
}

#[test]
fn pump_output_uses_all_edges_and_never_dumps_fuel() {
    let mut w = erekir_test_world();
    let mut pump = erekir_tile(KEY, 331, 0);
    pump.occupied = block_footprint(&w, KEY, 331).unwrap();
    for &p in &pump.occupied {
        w.floors[(i32::from(p as i16) * w.width + (p >> 16)) as usize] = 40;
    }
    w.tiles.insert(KEY, pump);
    let sink = (18 << 16) | 17;
    let mut tank = erekir_tile(sink, 286, 0);
    tank.occupied = vec![sink];
    w.tiles.insert(sink, tank);
    assert_eq!(accept_liquid(&w, KEY, 0, 60.), 40.);
    assert_eq!(accept_liquid(&w, KEY, 2, 2.), 0.);
    assert!(!accept_logistics_item(&w, KEY, 0));
    assert!(accept_logistics_item(&w, KEY, 4));
    simulate_liquids(&w, &NOOP, 1., &HashMap::new());
    let source = w.tiles.get(&KEY).unwrap().clone();
    let dest = w.tiles.get(&sink).unwrap().clone();
    assert_eq!(stored_liquid_amount(&source, 0), 39.85);
    assert_eq!(stored_liquid_amount(&source, 2), 0.1875);
    assert_eq!(dest.stored_liquid, 2);
    assert_eq!(stored_liquid_amount(&dest, 0), 0.);
}
