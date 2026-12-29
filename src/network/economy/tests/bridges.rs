use super::{erekir_test_world, erekir_tile};
use crate::{
    engine::save_io::{apply_msav_building_tail_revision, write_msav_building_chunk_for_version},
    network::{
        buildings::snapshot::encode_dynamic_tile_sync,
        codec::{read_tcp_packet, Writes},
        economy::{
            accept_liquid_from, accept_logistics_item_from, inventory_remove, inventory_total,
            offset_position, simulate_logistics, update_liquid_network, valid_bridge_link,
        },
        outbound::NOOP,
        wire::encode_block_snapshot,
        world::{DynamicTile, DynamicWorld},
    },
};
use std::collections::HashMap;

fn config(link: i32) -> Vec<u8> {
    let mut bytes = vec![1];
    bytes.write_i(link).unwrap();
    bytes
}

fn trace(data: &mut Vec<u8>, world: &DynamicWorld, key: i32, tick: i32, power: &HashMap<i32, f32>) {
    let t = world.tiles.get(&key).unwrap().clone();
    let mut body = vec![];
    encode_dynamic_tile_sync(&mut body, &t, power, Some(world)).unwrap();
    if tick % 120 == 0 {
        let frame = encode_block_snapshot(world, &t, power).unwrap().unwrap();
        assert_eq!(&read_tcp_packet(frame.as_slice()).unwrap()[11..], body);
        let chunk = write_msav_building_chunk_for_version(&t, 13).unwrap();
        assert_eq!(&chunk[5..], body);
        let mut copy: DynamicTile =
            serde_json::from_slice(&serde_json::to_vec(&t).unwrap()).unwrap();
        if tick % 360 == 0 {
            let count = if t.block < 290 {
                t.inventory.len()
            } else {
                usize::from(t.liquid_amount > 0.)
            };
            let power = usize::from(matches!(t.block, 263 | 294));
            let base = 9 + 2 + 6 * count + 6 * power + 2;
            assert_eq!(t.modifiers.time_scale, 1.);
            assert!(inventory_total(&t.inventory) <= 10);
            copy.building_data = None;
            copy.config.clear();
            apply_msav_building_tail_revision(&mut copy, &chunk[5 + base..], chunk[4]).unwrap();
            world.tiles.insert(key, copy);
        }
    }
    data.write_i(body.len() as i32).unwrap();
    data.extend_from_slice(&body);
}

#[test]
fn bridge_endpoints_match_buffer_power_warmup_link_changes_and_save_reloads() {
    let mut data = vec![];
    let a = (16 << 16) | 16;
    let feed = offset_position(a, 2);
    for (block, liquid) in [(262, 0), (263, 0), (293, 0), (294, 0), (293, 2), (294, 6)] {
        let world = erekir_test_world();
        let b = a + if matches!(block, 262 | 293) {
            4 << 16
        } else {
            12 << 16
        };
        for (key, id) in [(feed, 413), (a, block), (b, block)] {
            let mut t = erekir_tile(key, id, 0);
            t.occupied.push(key);
            world.tiles.insert(key, t);
        }
        data.write_s(liquid).unwrap();
        let mut production = (liquid != 0).then(|| super::campaign::Production::start(&world));
        let mut delivered = 0.;
        for tick in 1..=960 {
            let now = if tick < 630 { tick + 240 } else { tick - 629 } as f32;
            let enabled = !(160..=220).contains(&tick);
            let receiving = !(580..=722).contains(&tick);
            let boost = block == 262 && (255..=338).contains(&tick);
            let supply = match tick % 240 {
                0..=21 => 0.,
                22..=52 => 0.5,
                _ => 1.,
            };
            let link = if (406..=446).contains(&tick) { -1 } else { b };
            let reverse = if (844..=859).contains(&tick) { a } else { -1 };
            let drain = (tick % 150) >= 49;
            let item = ((tick * 7) % 22) as i16;
            data.write_f(now).unwrap();
            data.write_f(supply).unwrap();
            data.write_i(link).unwrap();
            data.write_i(reverse).unwrap();
            for flag in [enabled, receiving, boost, drain] {
                data.write_bool(flag).unwrap();
            }
            *world.game_state.simulation_time.write() = now;
            let power = HashMap::from([(a, supply), (b, 0.5)]);
            {
                let mut t = world.tiles.get_mut(&a).unwrap();
                t.enabled = enabled;
                t.config = config(link);
                t.power_stored = supply;
                if boost {
                    t.modifiers.apply_boost(1.75, 2.);
                }
                t.modifiers.update(1.);
            }
            {
                let mut t = world.tiles.get_mut(&b).unwrap();
                t.enabled = receiving;
                t.config = config(reverse);
                t.power_stored = 0.5;
                if drain {
                    if block < 290 {
                        if inventory_remove(&mut t.inventory, item, 1) {
                            delivered += 1.;
                        }
                    } else {
                        let take = t.liquid_amount.min(3.5);
                        t.liquid_amount -= take;
                        delivered += take;
                    }
                }
            }
            if block < 290 {
                let accepted = accept_logistics_item_from(&world, a, item, Some(feed), 0);
                data.write_bool(accepted).unwrap();
                simulate_logistics(&world, 1., &power);
            } else {
                let accepted = accept_liquid_from(&world, Some(feed), a, liquid, 5.25);
                data.write_f(accepted).unwrap();
                update_liquid_network(&world, &NOOP, 1., &power);
            }
            for pos in [a, b] {
                trace(&mut data, &world, pos, tick, &power);
            }
            if let Some(production) = &mut production {
                production.record(&world, &mut data);
            }
        }
        assert!(delivered > 50., "block {block} only delivered {delivered}");
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(dir).join("bridges.bin"), data).unwrap();
    }
}

#[test]
fn bridge_ingress_validates_direction_neighbor_team_and_malformed_payloads() {
    let world = erekir_test_world();
    let a = (16 << 16) | 16;
    let b = offset_position(a, 0);
    let c = offset_position(a, 1);
    let mut src = erekir_tile(a, 262, 0);
    src.config = config(b);
    world.tiles.insert(a, src.clone());
    world.tiles.insert(b, erekir_tile(b, 262, 0));
    world.tiles.insert(c, erekir_tile(c, 413, 0));
    assert_eq!(valid_bridge_link(&world, &src, 4), Some(b));
    assert!(!accept_logistics_item_from(&world, a, 0, Some(b), 0));
    assert!(accept_logistics_item_from(&world, a, 0, Some(c), 0));
    world.tiles.get_mut(&b).unwrap().config = config(a);
    assert!(valid_bridge_link(&world, &src, 4).is_none());
    world.tiles.get_mut(&b).unwrap().config.clear();
    world.tiles.get_mut(&b).unwrap().team = 2;
    assert!(valid_bridge_link(&world, &src, 4).is_none());
    src.config = vec![7, 127, 255, 255, 255, 0, 0, 0, 0];
    assert!(valid_bridge_link(&world, &src, 4).is_none());
    for raw in [vec![0; 9], vec![255; 10], vec![0; 125]] {
        let before = src.config.clone();
        assert!(apply_msav_building_tail_revision(&mut src, &raw, 1).is_err());
        assert_eq!(src.config, before);
    }
}
