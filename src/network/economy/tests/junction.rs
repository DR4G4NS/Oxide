use super::{erekir_test_world, erekir_tile};
use crate::{
    engine::save_io::{apply_msav_building_tail_revision, write_msav_building_chunk_for_version},
    network::{
        buildings::snapshot::encode_dynamic_tile_sync,
        codec::{read_tcp_packet, Writes},
        economy::{accept_logistics_item_from, offset_position, simulate_junctions},
        wire::encode_block_snapshot,
        world::DynamicTile,
    },
};
use std::collections::HashMap;

#[test]
fn four_junction_directions_retain_entry_times_through_congestion_boost_and_clock_reset() {
    let world = erekir_test_world();
    let pos = (16 << 16) | 16;
    let power = HashMap::new();
    let mut data = vec![];
    let mut accepted = 0;
    let mut delivered = 0;
    world.tiles.insert(pos, erekir_tile(pos, 261, 0));
    for d in 0..4 {
        let side = offset_position(pos, d);
        world.tiles.insert(side, erekir_tile(side, 413, 0));
    }
    for tick in 1..=960 {
        let now = if tick < 635 {
            (240 + tick) as f32
        } else {
            (tick - 634) as f32
        };
        *world.game_state.simulation_time.write() = now;
        data.write_f(now).unwrap();
        let boost = (250..=355).contains(&tick);
        let enabled = !(114..=158).contains(&tick);
        data.write_bool(enabled).unwrap();
        data.write_bool(boost).unwrap();
        {
            let mut t = world.tiles.get_mut(&pos).unwrap();
            t.enabled = enabled;
            if boost {
                t.modifiers.apply_boost(1.75, 2.);
            }
            t.modifiers.update(1.);
        }
        let mut mask = 0u8;
        for dir in 0..4u8 {
            let open = (tick + 17 * i32::from(dir)).rem_euclid(117) >= 35;
            world
                .tiles
                .get_mut(&offset_position(pos, dir))
                .unwrap()
                .enabled = open;
            let item = ((tick + 3 * i32::from(dir)) % 22) as i16;
            let from = offset_position(pos, (dir + 2) % 4);
            if accept_logistics_item_from(&world, pos, item, Some(from), 0) {
                mask |= 1 << dir;
                accepted += 1;
            }
            if open {
                mask |= 16 << dir;
            }
        }
        data.write_b(mask).unwrap();
        let before = world.tiles.get(&pos).unwrap().junction_items.clone();
        simulate_junctions(&world, 1.);
        let t = world.tiles.get(&pos).unwrap().clone();
        delivered += before.len() - t.junction_items.len();
        for dir in 0..4 {
            let n = before.iter().filter(|e| e.0 == dir).count();
            let m = t.junction_items.iter().filter(|e| e.0 == dir).count();
            assert!(n <= 6 && n - m <= 1);
        }
        let mut body = vec![];
        encode_dynamic_tile_sync(&mut body, &t, &power, Some(&world)).unwrap();
        if tick % 120 == 0 {
            let frame = encode_block_snapshot(&world, &t, &power).unwrap().unwrap();
            assert_eq!(&read_tcp_packet(frame.as_slice()).unwrap()[11..], body);
            let chunk = write_msav_building_chunk_for_version(&t, 13).unwrap();
            assert_eq!(&chunk[5..], body);
            let mut restored: DynamicTile =
                serde_json::from_slice(&serde_json::to_vec(&t).unwrap()).unwrap();
            apply_msav_building_tail_revision(&mut restored, &body[body.len() - 200..], 1).unwrap();
            let mut after = vec![];
            encode_dynamic_tile_sync(&mut after, &restored, &power, Some(&world)).unwrap();
            assert_eq!(body, after);
            world.tiles.insert(pos, restored);
        }
        data.write_i(body.len() as i32).unwrap();
        data.extend_from_slice(&body);
    }
    assert_eq!(
        accepted,
        delivered + world.tiles.get(&pos).unwrap().junction_items.len()
    );
    assert!(delivered > 400);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(dir).join("junction.bin"), data).unwrap();
    }
}

#[test]
fn obsolete_junction_item_width_and_malformed_buffers() {
    let mut tile = erekir_tile(0, 261, 0);
    let mut raw = vec![1, 1];
    raw.write_l((i64::from(10.5f32.to_bits()) << 8) | 3)
        .unwrap();
    raw.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
    apply_msav_building_tail_revision(&mut tile, &raw, 0).unwrap();
    let mut body = vec![];
    encode_dynamic_tile_sync(&mut body, &tile, &Default::default(), None).unwrap();
    let tail = &body[body.len() - 200..];
    assert_eq!(tail[0..2], [1, 6]);
    assert_eq!(
        i64::from_be_bytes(tail[2..10].try_into().unwrap()),
        (i64::from(10.5f32.to_bits()) << 16) | 3
    );
    let old = tile.junction_items.clone();
    for bytes in [
        vec![7, 6],
        vec![0, 255],
        vec![1, 0],
        raw[..10].to_vec(),
        vec![0; 9],
    ] {
        assert!(apply_msav_building_tail_revision(&mut tile, &bytes, 1).is_err());
        assert_eq!(tile.junction_items, old);
    }
}
