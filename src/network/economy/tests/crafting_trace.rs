use super::{erekir_test_world, erekir_tile};
use crate::{
    engine::save_io::{apply_msav_building_tail_revision, write_msav_building_chunk_for_version},
    game::{content::block_stats, production::recipe},
    network::{
        buildings::{
            base::set_liquid, construction::block_footprint, snapshot::encode_dynamic_tile_sync,
        },
        codec::{read_tcp_packet, Writes},
        economy::{
            accept_liquid, accept_logistics_item, crafting, inventory_count, inventory_remove,
            items_for_team, items_for_team_mut, simulate_factories, stored_liquid_amount,
        },
        wire::encode_block_snapshot,
        world::{BaseBuildingState, DynamicTile},
    },
};
use std::collections::HashMap;

const KEY: i32 = (16 << 16) | 16;
#[test]
fn loaded_factory_never_debits_the_core_or_ticks_twice() {
    let w = erekir_test_world();
    let mut tile = erekir_tile(KEY, 181, 0);
    tile.occupied = block_footprint(&w, KEY, 181).unwrap();
    w.base_buildings.insert(
        KEY,
        BaseBuildingState {
            block: 181,
            position: KEY,
            team: 1,
            inventory: vec![(5, 8)],
            health: 100.,
            occupied: tile.occupied.clone(),
        },
    );
    w.tiles.insert(KEY, tile);
    crate::network::buildings::construction::replacement::reconcile_map_origins(&w, false);
    items_for_team_mut(&w, 1)[5] = 18;
    let before = items_for_team(&w, 1);
    for tick in 0..480 {
        if tick == 213 {
            for _ in 0..6 {
                assert!(accept_logistics_item(&w, KEY, 5));
            }
        }
        simulate_factories(&w, 1., &HashMap::new());
        assert_eq!(before, items_for_team(&w, 1));
        if tick == 212 {
            assert!(w.tiles.get(&KEY).unwrap().inventory.is_empty());
        }
    }
    let result = w.tiles.get(&KEY).unwrap().clone();
    assert_eq!(inventory_count(&result.inventory, 3), 2);
    assert_eq!(inventory_count(&result.inventory, 5), 2);
    assert_eq!(w.base_buildings.get(&KEY).unwrap().inventory, vec![(5, 8)]);
}

fn floor(block: i16, pattern: usize, i: usize) -> i16 {
    match block {
        184 => [33, 37, if i % 3 == 0 { 38 } else { 37 }][pattern],
        330 => [33, 77, 79][pattern],
        332 => [33, 61, if i % 3 == 0 { 33 } else { 61 }][pattern],
        _ => 33,
    }
}

#[test]
fn crafters_match_item_stacks_liquid_rates_attribute_output_and_mid_cycle_snapshots() {
    let mut trace = vec![];
    let mut counts = [0; 4];
    for block in (0..447i16).filter(|&id| crafting::handles(id)) {
        let r = recipe(block).unwrap();
        for pattern in 0..3 {
            counts[0] += 1;
            let mut w = erekir_test_world();
            let mut tile = erekir_tile(KEY, block, 0);
            tile.occupied = block_footprint(&w, KEY, block).unwrap();
            trace.write_s(block).unwrap();
            for (i, &p) in tile.occupied.iter().enumerate() {
                let f = floor(block, pattern, i);
                w.floors[(i32::from(p as i16) * w.width + (p >> 16)) as usize] = f;
                trace.write_i(p).unwrap();
                trace.write_s(f).unwrap();
            }
            w.tiles.insert(KEY, tile);
            let mut production = super::campaign::Production::start(&w);
            for tick in 1..=720 {
                counts[1] += 1;
                let dt = if pattern == 0 {
                    1.
                } else {
                    match tick % 11 {
                        0 => 0.5,
                        3 => 1.25,
                        _ => 1.,
                    }
                };
                *w.game_state.simulation_time.write() += dt;
                let power = if pattern == 0 {
                    1.
                } else {
                    match tick % 169 {
                        32..=47 => 0.,
                        94..=139 => 0.65,
                        _ => 1.,
                    }
                };
                let ambient = if pattern == 2 && (260..=420).contains(&tick) {
                    0.2
                } else {
                    0.
                };
                let cheat = pattern == 1 && (510..=570).contains(&tick);
                let enabled = pattern == 0 || !(51..=75).contains(&(tick % 255));
                let boost = block_stats(block).can_overdrive
                    && pattern > 0
                    && (146..=165).contains(&(tick % 208));
                let drain = (tick % 51 == 0 && pattern < 2) || tick % 277 == 0;
                let give = tick == 1 || tick % 91 == 0;
                for v in [dt, power, ambient] {
                    trace.write_f(v).unwrap();
                }
                for v in [cheat, enabled, boost, drain] {
                    trace.write_bool(v).unwrap();
                }
                {
                    let mut state = w.wave_rules.write();
                    state.team_rules.entry(1).or_default().cheat = cheat;
                    for key in ["heat", "steam", "spores"] {
                        state.attributes.insert(key.into(), ambient);
                    }
                }
                {
                    let mut t = w.tiles.get_mut(&KEY).unwrap();
                    t.enabled = enabled;
                    if boost {
                        t.modifiers.apply_boost(1.75, 4.);
                    }
                    t.modifiers.update(dt);
                    if drain {
                        for &(item, _) in &r.products {
                            let n = inventory_count(&t.inventory, item);
                            if n > 0 {
                                inventory_remove(&mut t.inventory, item, n);
                            }
                        }
                        for &(id, _, _) in &r.fluids {
                            set_liquid(&mut t, id, 0.);
                            if id == 3 {
                                t.output_liquid_amount = 0.;
                            }
                        }
                    }
                }
                trace
                    .write_b(if give { r.items.len() as u8 } else { 0 })
                    .unwrap();
                if give {
                    for &(id, n) in &r.items {
                        trace.write_s(id).unwrap();
                        trace.write_i(n * 3).unwrap();
                        let count = (0..n * 3)
                            .filter(|_| accept_logistics_item(&w, KEY, id))
                            .count();
                        trace.write_i(count as i32).unwrap();
                    }
                }
                trace.write_b(r.liquids.len() as u8).unwrap();
                for &(id, rate) in &r.liquids {
                    let count = match tick % 169 {
                        1 => rate * 0.125,
                        7 => rate * 10.5,
                        24 | 85 => rate * 120.,
                        _ => 0.,
                    };
                    let accepted = if count > 0. {
                        accept_liquid(&w, KEY, id, count)
                    } else {
                        0.
                    };
                    trace.write_s(id).unwrap();
                    trace.write_f(count).unwrap();
                    trace.write_f(accepted).unwrap();
                }
                let t = w.tiles.get(&KEY).unwrap().clone();
                let received = if pattern == 0 {
                    r.heat
                } else {
                    r.heat
                        * match tick % 275 {
                            0..=32 => 0.,
                            33..=86 => 0.375,
                            87..=123 => 0.75,
                            124..=228 => 1.75,
                            _ => 0.125,
                        }
                };
                trace.write_f(received).unwrap();
                crafting::advance(&w, t, dt, power, received);
                let power = HashMap::from([(KEY, power)]);
                let mut t = w.tiles.get(&KEY).unwrap().clone();
                let mut body = vec![];
                encode_dynamic_tile_sync(&mut body, &t, &power, Some(&w)).unwrap();
                trace
                    .write_bool(super::super::strategic::active(&w, &t))
                    .unwrap();
                super::write_production_sensors(&w, KEY, true, &mut trace);
                if crate::network::economy::heat::handles(block) {
                    super::write_heat_sensor(&w, KEY, &mut trace);
                }
                trace.write_s(body.len() as i16).unwrap();
                trace.extend_from_slice(&body);
                if tick % 120 == 0 {
                    let packet = encode_block_snapshot(&w, &t, &power).unwrap().unwrap();
                    assert_eq!(&read_tcp_packet(packet.as_slice()).unwrap()[11..], body);
                    let chunk = write_msav_building_chunk_for_version(&t, 13).unwrap();
                    assert_eq!(&chunk[5..], body);
                    let json = serde_json::to_vec(&t).unwrap();
                    t = serde_json::from_slice::<DynamicTile>(&json).unwrap();
                    assert!(t.valid_building_data());
                    if tick == 480 {
                        let end = if block == 330 || block_stats(block).heat_output > 0. {
                            12
                        } else {
                            8
                        };
                        let tail = &body[body.len() - end..];
                        let revision = block_stats(block).revision;
                        t.building_data = None;
                        assert!(apply_msav_building_tail_revision(
                            &mut t,
                            &tail[..end - 1],
                            revision
                        )
                        .is_err());
                        apply_msav_building_tail_revision(&mut t, tail, revision).unwrap();
                        counts[3] += 1;
                    }
                    w.tiles.insert(KEY, t);
                    counts[2] += 1;
                }
                production.record(&w, &mut trace);
            }
        }
    }
    assert_eq!(counts, [90, 64800, 540, 90]);
    if let Ok(dir) = std::env::var("OXIDE_CRAFT_FIXTURES") {
        std::fs::write(format!("{dir}/crafts.bin"), trace).unwrap();
    }
}

#[test]
fn centrifuge_and_mixer_keep_their_input_separate_and_dump_the_product() {
    for (block, item, input, output) in [(211, 4, 1, 6), (189, 6, 0, 3)] {
        let w = erekir_test_world();
        let mut tile = erekir_tile(KEY, block, 0);
        tile.occupied = block_footprint(&w, KEY, block).unwrap();
        let sink = (18 << 16) | 17;
        let mut tank = erekir_tile(sink, 289, 0);
        tank.occupied = block_footprint(&w, sink, 289).unwrap();
        w.tiles.insert(sink, tank);
        w.tiles.insert(KEY, tile);
        assert!(accept_logistics_item(&w, KEY, item));
        assert_eq!(accept_liquid(&w, KEY, output, 12.), 0.);
        assert_eq!(accept_liquid(&w, KEY, input, 30.), 30.);
        for _ in 0..9 {
            let t = w.tiles.get(&KEY).unwrap().clone();
            crafting::advance(&w, t, 1., 1., 0.);
        }
        let t = w.tiles.get(&KEY).unwrap().clone();
        let tank = w.tiles.get(&sink).unwrap().clone();
        assert!(stored_liquid_amount(&tank, output) > 0.);
        assert_eq!(stored_liquid_amount(&tank, input), 0.);
        assert!(stored_liquid_amount(&t, input) > 0.);
        assert!(stored_liquid_amount(&t, output) > 0.);
    }
}
