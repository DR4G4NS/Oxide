use super::{erekir_test_world, erekir_tile};
use crate::{
    game::content::{block_size, block_stats},
    network::{
        buildings::{base::set_liquid, construction::block_footprint, placement::after_placement},
        codec::{read_tcp_packet, Writes},
        economy::{accept_liquid_from, liquid_capacity, simulate_liquids, stored_liquid_amount},
        wire::encode_block_snapshot,
        world::{stamp_new_building, DynamicTile, DynamicWorld},
    },
};
use std::collections::HashMap;

const CENTER: i32 = (18 << 16) | 18;

fn record(name: &str, bytes: &[u8]) {
    if let Some(folder) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&folder).join(name), bytes).unwrap();
    }
}

fn place(w: &DynamicWorld, at: i32, block: i16, rotation: u8, team: u8) -> DynamicTile {
    let mut t = erekir_tile(at, block, rotation);
    t.team = team;
    t.occupied = block_footprint(w, at, block).unwrap();
    t.health = crate::game::content::block_health(block);
    stamp_new_building(w, &mut t);
    w.tiles.insert(at, t);
    after_placement(w, at, &[]);
    w.tiles.get(&at).unwrap().clone()
}

#[test]
fn all_liquid_modules_check_inlet_filter_capacity_and_residual_stock() {
    let mut bytes = Vec::new();
    let mut cases = 0;
    let w = erekir_test_world();
    for id in 0..447 {
        let spec = block_stats(id);
        assert_eq!(
            liquid_capacity(id),
            spec.has_liquids.then_some(spec.liquid_capacity),
            "block {id}"
        );
        if !spec.has_liquids {
            continue;
        }
        w.tiles.clear();
        w.tile_footprint.clear();
        let west = CENTER - ((1 + (i32::from(spec.size) - 1) / 2) << 16);
        place(&w, west, 286, 0, 1);
        let empty = place(&w, CENTER, id, 0, 1);
        bytes.write_s(id).unwrap();
        bytes.write_f(spec.liquid_capacity).unwrap();
        for setup in 0..4 {
            for liquid in 0..11 {
                let mut t = empty.clone();
                t.enabled = setup != 1;
                set_liquid(
                    &mut t,
                    0,
                    match setup {
                        2 => 0.25,
                        3 => 0.125,
                        _ => 0.,
                    },
                );
                w.tiles.insert(CENTER, t);
                let moved = accept_liquid_from(&w, Some(west), CENTER, liquid, 1.25);
                let receiver = w.tiles.get(&CENTER).unwrap();
                bytes.write_f(moved).unwrap();
                for check in [0, liquid] {
                    bytes
                        .write_f(stored_liquid_amount(&receiver, check))
                        .unwrap();
                }
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 4708);
    record("tank-inputs.bin", &bytes);
}

fn outlets(block: i16, mode: u8) -> Vec<(i32, i32)> {
    let size = i32::from(block_size(block));
    let low = -((size - 1) / 2);
    let high = size / 2;
    let mut edges = Vec::new();
    for n in low..=high {
        for (x, y, step) in [
            (high + 1, n, 65536),
            (n, high + 1, 1),
            (low - 1, n, -65536),
            (n, low - 1, -1),
        ] {
            edges.push((CENTER + x * 65536 + y, step));
        }
    }
    if mode == 1 {
        edges.reverse();
    }
    if mode == 4 {
        edges.truncate(1);
    }
    edges
}

fn route(bytes: &mut Vec<u8>, block: i16, mode: u8, liquid: i16) {
    let w = erekir_test_world();
    place(&w, CENTER, block, 0, 1);
    let capacity = block_stats(block).liquid_capacity;
    let edges = outlets(block, mode);
    let mut sinks = Vec::new();
    let mut junctions = Vec::new();
    bytes.write_s(block).unwrap();
    bytes.write_s(liquid).unwrap();
    let mut production = (liquid != 0).then(|| super::campaign::Production::start(&w));
    bytes.extend([mode, edges.len() as u8]);
    for (slot, (start, step)) in edges.into_iter().enumerate() {
        let team = if mode == 2 && slot % 3 == 1 { 2 } else { 1 };
        let hops = match mode {
            3 => 1,
            4 => 19,
            _ => 0,
        };
        bytes.write_i(start).unwrap();
        bytes.write_i(step).unwrap();
        bytes.extend([team, hops as u8]);
        for j in 0..hops {
            let pos = start + step * j;
            let junction = if (slot + j as usize) % 2 == 0 {
                292
            } else {
                297
            };
            place(&w, pos, junction, 0, 1);
            junctions.push(pos);
        }
        let pos = start + step * hops;
        place(&w, pos, 289, 0, team);
        w.tiles.get_mut(&pos).unwrap().enabled = false;
        sinks.push(pos);
    }
    let mut delivered = false;
    for tick in 1..=480 {
        let enabled = tick % 71 > 12;
        // Deplete the balance below the starting threshold part-way through
        // a perimeter, including source inventories at the two adjacent floats.
        let source = if mode == 5 {
            let cutoff = 0.0001_f32;
            [cutoff.next_down(), cutoff, cutoff.next_up(), 0.00025][tick % 4]
        } else {
            (capacity * ((tick % 29) as f32 + 1.) / 32.).min(capacity)
        };
        {
            let mut tile = w.tiles.get_mut(&CENTER).unwrap();
            tile.enabled = enabled;
            set_liquid(&mut tile, liquid, source);
        }
        let open = tick % 33 >= 11;
        for p in &junctions {
            w.tiles.get_mut(p).unwrap().enabled = open;
        }
        bytes.write_bool(enabled).unwrap();
        bytes.write_bool(open).unwrap();
        bytes.write_f(source).unwrap();
        for (i, p) in sinks.iter().enumerate() {
            let amount = if mode == 5 {
                0.
            } else {
                ((tick * 3 + i * 29) % 121) as f32
            };
            set_liquid(&mut w.tiles.get_mut(p).unwrap(), liquid, amount);
            bytes.write_f(amount).unwrap();
        }
        simulate_liquids(&w, &crate::network::outbound::NOOP, 1., &HashMap::new());
        let tile = w.tiles.get(&CENTER).unwrap().clone();
        let remaining = stored_liquid_amount(&tile, liquid);
        bytes.write_f(remaining).unwrap();
        if !enabled || (!open && matches!(mode, 3 | 4)) || source <= 0.0001 {
            assert_eq!(remaining, source);
        } else if mode == 5 {
            assert!(remaining > 0. && remaining < source / 8.);
            for p in &sinks {
                assert!(stored_liquid_amount(&w.tiles.get(p).unwrap(), liquid) > 0.);
            }
        }
        delivered |= remaining < source;
        for p in &sinks {
            bytes
                .write_f(stored_liquid_amount(&w.tiles.get(p).unwrap(), liquid))
                .unwrap();
        }
        if tick % 120 == 0 {
            let frame = encode_block_snapshot(&w, &tile, &HashMap::new())
                .unwrap()
                .unwrap();
            let packet = read_tcp_packet(frame.as_slice()).unwrap();
            let body = &packet[11..];
            bytes.write_us(u16::try_from(body.len()).unwrap()).unwrap();
            bytes.extend_from_slice(body);
            let saved = serde_json::to_vec(&tile).unwrap();
            w.tiles
                .insert(CENTER, serde_json::from_slice(&saved).unwrap());
        }
        if let Some(production) = &mut production {
            production.record(&w, bytes);
        }
    }
    assert!(delivered, "no delivery from {block} mode {mode}");
}

#[test]
fn liquid_tanks_dump_across_every_edge_with_order_and_junctions() {
    let mut bytes = Vec::new();
    for block in [289, 290, 291, 299, 300, 301] {
        for mode in 0..6 {
            route(&mut bytes, block, mode, 0);
            route(&mut bytes, block, mode, [1, 2, 3, 5, 6, 7][mode as usize]);
        }
    }
    record("tank-outlets.bin", &bytes);
}

#[test]
fn pressure_and_sync_ignore_a_stale_copy_of_the_active_liquid() {
    use crate::network::{buildings::snapshot::write_liquid_module, economy::same_liquid_amount};

    for block in [286, 291, 293, 298, 408, 409] {
        let mut t = erekir_tile(CENTER, block, 0);
        set_liquid(&mut t, 0, 0.125);
        set_liquid(&mut t, 1, 10.);
        t.liquid_amount = 6.5;
        assert_eq!(same_liquid_amount(&t, 1), 6.5);
        assert_eq!(same_liquid_amount(&t, 0), 0.125);
        let mut body = Vec::new();
        write_liquid_module(&mut body, &t).unwrap();
        let mut expected = Vec::new();
        expected.write_s(2).unwrap();
        for (liquid, amount) in [(0, 0.125), (1, 6.5)] {
            expected.write_s(liquid).unwrap();
            expected.write_f(amount).unwrap();
        }
        assert_eq!(body, expected);
    }
}

#[test]
fn consumer_liquids_never_dump_into_a_neighboring_router() {
    for (block, liquid) in [
        (249, 0),
        (252, 9),
        (281, 9),
        (393, 10),
        (394, 10),
        (395, 10),
        (434, 3),
    ] {
        let w = erekir_test_world();
        place(&w, CENTER, block, 0, 1);
        let edge = CENTER + ((i32::from(block_size(block)) / 2 + 1) << 16);
        place(&w, edge, 289, 0, 1);
        w.tiles.get_mut(&edge).unwrap().enabled = false;
        let capacity = block_stats(block).liquid_capacity;
        let accepted = accept_liquid_from(&w, Some(edge), CENTER, liquid, capacity + 1.);
        assert_eq!(accepted, capacity, "block {block}");
        simulate_liquids(&w, &crate::network::outbound::NOOP, 1., &HashMap::new());
        assert_eq!(
            stored_liquid_amount(&w.tiles.get(&edge).unwrap(), liquid),
            0.,
            "block {block}"
        );
        assert_eq!(
            stored_liquid_amount(&w.tiles.get(&CENTER).unwrap(), liquid),
            capacity,
            "block {block}"
        );
    }
}

mod turns;
