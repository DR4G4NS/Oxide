use super::{erekir_test_world, erekir_tile, sorter_config};
use crate::network::{
    buildings::{router, snapshot::encode_dynamic_tile_sync},
    codec::{read_tcp_packet, Writes},
    economy::{accept_logistics_item_from, offset_position, spec::can_receive},
    wire::encode_block_snapshot,
};

mod bridges;
mod fluids;
mod items;
mod outlets;
mod outputs;

const PORT_LAYOUTS: [[usize; 4]; 4] = [[1, 0, 2, 3], [2, 3, 1, 0], [0, 3, 1, 2], [3, 2, 1, 0]];

const CENTER: i32 = (16 << 16) | 16;

#[test]
fn per_item_router_cycles_and_instant_side_selection_track_960_ticks() {
    let mut data = Vec::new();
    for (id, manual) in (264..=269)
        .map(|id| (id, false))
        .chain([(266, true), (267, true)])
    {
        let mut world = erekir_test_world();
        world.floors.fill(33);
        let mut center = erekir_tile(CENTER, id, 0);
        center.occupied = if id == 267 {
            vec![CENTER, CENTER + 1, CENTER + 65536, CENTER + 65537]
        } else {
            vec![CENTER]
        };
        if manual {
            for &cell in &center.occupied {
                world.tile_footprint.insert(cell, CENTER);
            }
        }
        if matches!(id, 264 | 265) {
            center.config = sorter_config(1);
        }
        if matches!(id, 264 | 265 | 268 | 269) {
            super::rebuilt::rebuild(&mut world, center);
        } else {
            world.tiles.insert(CENTER, center);
        }
        let ports: Vec<i32> = if id == 267 {
            vec![
                (2, 0),
                (2, 1),
                (1, 2),
                (0, 2),
                (-1, 1),
                (-1, 0),
                (0, -1),
                (1, -1),
            ]
            .into_iter()
            .map(|(dx, dy)| CENTER + (dx << 16) + dy)
            .collect()
        } else {
            (0..4).map(|d| offset_position(CENTER, d)).collect()
        };
        for &key in &ports {
            let mut sink = erekir_tile(key, 266, 0);
            sink.occupied.push(key);
            world.tiles.insert(key, sink);
        }
        let mut sent = 0;
        for tick in 1..=960i32 {
            if manual {
                let mut pilot = crate::network::units::test_session(1);
                pilot.controlled_unit = crate::network::world::ControlledUnit::Building(CENTER);
                pilot.mouse_x = (tick * 71 % 257) as f32;
                pilot.mouse_y = (tick * 53 % 257) as f32;
                pilot.shooting = tick % 51 >= 8;
                world.player_sessions.insert(pilot.unit_id, pilot);
            }
            let item = ((tick / 7) % 3) as i16;
            let enabled = tick % 89 >= 15;
            let from = (tick as usize / 31) % ports.len();
            let mut mask = 0;
            for (i, &key) in ports.iter().enumerate() {
                let open = tick % 123 > 7 && (tick + 11 * i as i32) % 59 >= 16;
                let mut port = world.tiles.get_mut(&key).unwrap();
                port.stored_item = if open { -1 } else { 20 };
                port.stored_amount = i32::from(!open);
                if open {
                    mask |= 1 << i;
                }
            }
            world.tiles.get_mut(&CENTER).unwrap().enabled = enabled;
            let before = world.tiles.get(&CENTER).unwrap().rotation;
            let forecast = can_receive(&world, CENTER, item, Some(ports[from]), 0);
            assert_eq!(world.tiles.get(&CENTER).unwrap().rotation, before);
            for &p in &ports {
                assert!(!matches!(world.tiles.get(&p).unwrap().stored_item, 0..=2));
            }
            let ok = accept_logistics_item_from(&world, CENTER, item, Some(ports[from]), 0);
            assert_eq!(ok, forecast);
            if matches!(id, 266 | 267) {
                let t = world.tiles.get(&CENTER).unwrap().clone();
                router::advance(&world, t, 1.);
            }
            let mut chosen = 255;
            for (i, &key) in ports.iter().enumerate() {
                if matches!(world.tiles.get(&key).unwrap().stored_item, 0..=2) {
                    assert_eq!(chosen, 255);
                    chosen = i as u8;
                    sent += 1;
                }
            }
            data.write_b(mask).unwrap();
            data.write_b(from as u8).unwrap();
            data.write_bool(enabled).unwrap();
            data.write_bool(ok).unwrap();
            data.write_b(chosen).unwrap();
            let t = world.tiles.get(&CENTER).unwrap().clone();
            let mut body = vec![];
            let power = Default::default();
            encode_dynamic_tile_sync(&mut body, &t, &power, Some(&world)).unwrap();
            if tick % 120 == 0 {
                let packet = encode_block_snapshot(&world, &t, &power).unwrap().unwrap();
                assert_eq!(&read_tcp_packet(packet.as_slice()).unwrap()[11..], body);
                let json = serde_json::to_vec(&t).unwrap();
                world
                    .tiles
                    .insert(CENTER, serde_json::from_slice(&json).unwrap());
            }
            data.write_i(body.len() as i32).unwrap();
            data.extend_from_slice(&body);
        }
        if manual && id == 267 {
            // The east and north references resolve to the distributor
            // itself. Only west and south can take this controller's item.
            assert_eq!(sent, 71);
        } else {
            assert!(sent >= 80, "block {id} manual={manual} delivered {sent}");
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(dir).join("routing.bin"), data).unwrap();
    }
}

#[test]
fn serial_gates_do_not_recurse_into_a_third_instant_output() {
    let world = erekir_test_world();
    for id in [264, 265, 268, 269] {
        world.tiles.clear();
        let mut t = erekir_tile(CENTER, id, 0);
        t.config = sorter_config(1);
        world.tiles.insert(CENTER, t);
        let source = offset_position(CENTER, 2);
        world.tiles.insert(source, erekir_tile(source, 268, 0));
        for d in [1, 3] {
            let p = offset_position(CENTER, d);
            world.tiles.insert(p, erekir_tile(p, 269, 0));
            let sink = offset_position(p, d);
            world.tiles.insert(sink, erekir_tile(sink, 266, 0));
        }
        assert!(!accept_logistics_item_from(
            &world,
            CENTER,
            i16::from(id == 265),
            Some(source),
            0
        ));
        assert!(world
            .tiles
            .iter()
            .all(|t| t.stored_amount == 0 && t.rotation == 0));
    }
}

#[test]
fn router_placement_native_reload_and_reopened_ports_keep_the_proximity_order() {
    use crate::engine::msav_roundtrip::{load_msav_world, save_msav_world};
    use crate::network::{
        buildings::{
            construction::{block_footprint, rebuild_footprints},
            placement::{after_placement, remove_building_from_world},
        },
        codec::Reads,
        world::{stamp_new_building, DynamicWorld},
    };
    use std::{io::Read, path::PathBuf, sync::Arc};

    fn place(w: &DynamicWorld, p: i32, id: i16, identity: Option<u64>) {
        let mut tile = erekir_tile(p, id, 0);
        tile.occupied = block_footprint(w, p, id).unwrap();
        tile.health = crate::game::content::block_health(id);
        if let Some(identity) = identity {
            tile.generation = identity;
        } else {
            stamp_new_building(w, &mut tile);
        }
        w.tiles.insert(p, tile);
        after_placement(w, p, &[]);
    }

    let input = std::env::var_os("OXIDE_PORT_READBACK")
        .map(|dir| std::fs::read(PathBuf::from(dir).join("ports.bin")).unwrap());
    let mut oracle = input.as_deref();
    let mut schedule = Vec::new();
    for id in [266, 267] {
        let ports = if id == 266 {
            (0..4)
                .map(|d| offset_position(CENTER, d))
                .collect::<Vec<_>>()
        } else {
            [
                (2, 0),
                (2, 1),
                (1, 2),
                (0, 2),
                (-1, 1),
                (-1, 0),
                (0, -1),
                (1, -1),
            ]
            .map(|(x, y)| CENTER + (x << 16) + y)
            .to_vec()
        };
        let n = ports.len();
        for variant in 0..6 {
            let before = [0, n / 2, n][variant % 3];
            let order = (0..n)
                .map(|i| if variant < 3 { (i + 1) % n } else { n - 1 - i })
                .collect::<Vec<_>>();
            schedule.write_s(id).unwrap();
            schedule.write_b(before as u8).unwrap();
            schedule.extend(order.iter().map(|&i| i as u8));
            let mut w = Arc::new(erekir_test_world());
            for phase in 0..2 {
                let hashes = oracle
                    .as_mut()
                    .map(|r| (0..n).map(|_| r.read_i().unwrap()).collect::<Vec<_>>());
                // JVM identities are independent inputs. Run the same
                // placement and reload paths as production with those IDs.
                let identity = |i: usize| hashes.as_ref().map(|h| h[i] as u32 as u64);
                if phase == 0 {
                    for &i in &order[..before] {
                        place(&w, ports[i], 266, identity(i));
                    }
                    if variant >= 3 {
                        let world = Arc::get_mut(&mut w).unwrap();
                        world.floors.fill(33);
                        super::rebuilt::rebuild(world, erekir_tile(CENTER, id, 0));
                    } else {
                        place(&w, CENTER, id, None);
                    }
                    for &i in &order[before..] {
                        place(&w, ports[i], 266, identity(i));
                    }
                } else {
                    // Distributors use every port as a cursor. Unlike a fresh
                    // schematic placement, a save must keep cursors above 3.
                    if id == 267 {
                        w.tiles.get_mut(&CENTER).unwrap().rotation = 4 + order[0] as u8 % 4;
                    }
                    let cursor = w.tiles.get(&CENTER).unwrap().rotation;
                    let bytes = save_msav_world(&w).unwrap();
                    w = load_msav_world(&bytes, "router-ports").unwrap();
                    assert_eq!(w.tiles.get(&CENTER).unwrap().rotation, cursor);
                    for (i, p) in ports.iter().enumerate() {
                        if let Some(hash) = identity(i) {
                            w.tiles.get_mut(p).unwrap().generation = hash;
                        }
                    }
                    let t = w.tiles.get(&CENTER).unwrap().clone();
                    assert_eq!(t.stored_amount, 1);
                    assert_eq!(t.transport_progress, 0.);
                    assert!(!router::Router::uninitialized(&t));
                    if hashes.is_some() {
                        // Loading already indexed the native identities. Recompute
                        // once with the observed JVM identities substituted above.
                        router::proximity::initialize(&w, &t, None);
                    }
                }
                let proximity = || {
                    let t = w.tiles.get(&CENTER).unwrap().clone();
                    router::neighbors(&w, &t)
                        .into_iter()
                        .map(|(pos, _)| ports.iter().position(|&p| p == pos).unwrap())
                        .collect::<Vec<_>>()
                };
                let initial = proximity();
                assert_eq!(initial.len(), n);
                if phase == 0 {
                    assert_eq!(initial[before..], order[before..]);
                }
                let mut deliveries = 0;
                for step in 1..=480 {
                    if matches!(step, 129 | 287) {
                        let live = w.tiles.get(&CENTER).unwrap().clone();
                        let rotated = crate::network::wire::tile_config::rotate_authorized(
                            &w,
                            &live,
                            step == 129,
                        );
                        assert_eq!(rotated, Some(CENTER));
                    }
                    if step == 160 {
                        let key = ports[order[0]];
                        remove_building_from_world(&w, key).unwrap();
                        assert_eq!(proximity().len(), n - 1);
                        let hash = oracle.as_mut().map(|r| r.read_i().unwrap() as u32 as u64);
                        place(&w, key, 266, hash);
                        assert_eq!(proximity().last(), Some(&order[0]));
                    }
                    if matches!(step, 1 | 129 | 160 | 287) {
                        if let Some(r) = oracle.as_mut() {
                            for idx in proximity() {
                                assert_eq!(
                                    r.read_b().unwrap(),
                                    idx as u8,
                                    "order {id}/{variant}/{phase}/{step}"
                                );
                            }
                        }
                    }
                    let mut mask = 0u8;
                    for (i, &p) in ports.iter().enumerate() {
                        let open = step % 80 >= 10 && (step + 13 * i) % 53 > 9;
                        let mut q = w.tiles.get_mut(&p).unwrap();
                        q.stored_item = if open { -1 } else { 20 };
                        q.stored_amount = i32::from(!open);
                        if open {
                            mask |= 1 << i;
                        }
                    }
                    let item = (step / 9 % 3) as i16;
                    schedule.extend([mask, item as u8]);
                    accept_logistics_item_from(&w, CENTER, item, Some(ports[0]), 0);
                    let center = w.tiles.get(&CENTER).unwrap().clone();
                    router::advance(&w, center, 1.);
                    let mut chosen = 255;
                    for (i, p) in ports.iter().enumerate() {
                        if matches!(w.tiles.get(p).unwrap().stored_item, 0..=2) {
                            assert_eq!(chosen, 255);
                            assert_ne!(mask & (1 << i), 0);
                            chosen = i as u8;
                            deliveries += 1;
                        }
                    }
                    if let Some(r) = oracle.as_mut() {
                        assert_eq!(
                            chosen,
                            r.read_b().unwrap(),
                            "delivery {id}/{variant}/{phase}/{step}"
                        );
                    }
                    if step % 120 == 0 {
                        let t = w.tiles.get(&CENTER).unwrap().clone();
                        let packet = encode_block_snapshot(&w, &t, &Default::default())
                            .unwrap()
                            .unwrap();
                        if let Some(r) = oracle.as_mut() {
                            let mut bytes = vec![0; r.read_i().unwrap() as usize];
                            r.read_exact(&mut bytes).unwrap();
                            assert_eq!(read_tcp_packet(packet.as_slice()).unwrap()[11..], bytes);
                        }
                        let json = serde_json::to_vec(&t).unwrap();
                        let saved = proximity();
                        w.tiles
                            .insert(CENTER, serde_json::from_slice(&json).unwrap());
                        rebuild_footprints(&w);
                        assert_eq!(proximity(), saved);
                    }
                }
                assert!(deliveries >= 48);
            }
        }
    }
    if let Some(rest) = oracle {
        assert!(rest.is_empty());
    }
    // Include all content IDs, even non-updating blocks. The order
    // matters for ties in subsequent deliveries and proximity callbacks.
    let mut perimeter = 0;
    for id in 0..crate::game::content::BLOCK_COUNT as i16 {
        let size = crate::game::content::block_size(id);
        let edges = router::edge_offsets(id);
        assert_eq!(edges.len(), 4 * usize::from(size));
        perimeter += edges.len();
        schedule.push(size);
        for (x, y) in edges {
            schedule.extend([x as u8, y as u8]);
        }
    }
    assert_eq!(perimeter, 3752);
    if let Some(dir) = std::env::var_os("OXIDE_PORT_FIXTURES") {
        std::fs::write(PathBuf::from(dir).join("proximity.bin"), schedule).unwrap();
    }
}
