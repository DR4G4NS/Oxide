use super::{erekir_test_world, erekir_tile, sorter_config};
use crate::network::{
    buildings::{router, snapshot::encode_dynamic_tile_sync},
    codec::{read_tcp_packet, Writes},
    economy::{accept_logistics_item_from, offset_position, spec::can_receive},
    wire::encode_block_snapshot,
};

const CENTER: i32 = (16 << 16) | 16;

#[test]
fn per_item_router_cycles_and_instant_side_selection_track_960_ticks() {
    let mut data = Vec::new();
    for id in [264, 265, 266, 267, 268, 269] {
        let world = erekir_test_world();
        let mut center = erekir_tile(CENTER, id, 0);
        center.occupied = if id == 267 {
            vec![CENTER, CENTER + 1, CENTER + 65536, CENTER + 65537]
        } else {
            vec![CENTER]
        };
        if matches!(id, 264 | 265) {
            center.config = sorter_config(1);
        }
        world.tiles.insert(CENTER, center);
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
        assert!(sent >= 80, "block {id} delivered {sent}");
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
