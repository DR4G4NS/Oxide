use crate::{
    engine::{
        save_io::{apply_msav_building_tail_revision, write_msav_building_chunk_for_version},
        world_stream::NetworkBuilding,
    },
    game::content::{block_health, block_stats},
    network::{
        buildings::snapshot::encode_dynamic_tile_sync,
        codec::Writes,
        wire::{load_tiles, network_building_tile},
        world::DynamicTile,
    },
};

fn from_body(block: i16, inventory: Vec<(i16, i32)>, extra_data: Vec<u8>) -> DynamicTile {
    let position = ((i32::from(block) % 32 + 8) << 16) | 16;
    let building = NetworkBuilding {
        block,
        position,
        inventory,
        extra_data,
        revision: block_stats(block).revision,
        modifiers: Default::default(),
        health: block_health(block),
        rotation: 0,
        team: 1,
        power_links: Vec::new(),
        power_status: 0.,
        liquids: Vec::new(),
        enabled: true,
    };
    network_building_tile(&building, vec![position])
}

#[test]
fn distribution_settings_and_cargo_survive_map_join_and_save() {
    let mut data = vec![];
    let mut records = 0;
    for block in [
        259, 264, 265, 266, 267, 268, 269, 270, 271, 272, 273, 274, 275, 276, 277, 278, 279, 280,
        281, 282, 412, 414,
    ] {
        let mut raw = Vec::new();
        let mut inventory = Vec::new();
        let count = match block {
            259 | 279 => 7,
            266 | 267 | 272..=276 => 1,
            271 => 48,
            277 => 3,
            280..=282 => 8,
            _ => 0,
        };
        if count > 0 {
            inventory.push((3, count));
        }
        match block {
            259 | 279 => {
                raw.write_i((9 << 16) | 16).unwrap();
                raw.write_f(0.625).unwrap();
            }
            264 | 265 | 270 | 274 | 278 | 280 | 282 | 412 | 414 => {
                raw.write_s(3).unwrap();
                if block == 278 {
                    raw.write_s(17).unwrap();
                }
                if block == 282 {
                    raw.write_bool(true).unwrap();
                }
            }
            271 => {
                raw.write_i((9 << 16) | 16).unwrap();
                raw.write_f(175.25).unwrap();
                raw.write_b(2).unwrap();
            }
            272 | 273 => raw.write_b(3).unwrap(),
            281 => raw.write_i(1_200_033).unwrap(),
            _ => {}
        }
        let t = from_body(block, inventory, raw.clone());
        match block {
            259 | 279 => {
                assert_eq!(t.stack_link, (9 << 16) | 16);
                assert_eq!(t.stack_cooldown, 0.625);
                assert_eq!(t.conveyor_items.len(), 7);
            }
            266 | 267 | 272..=276 => assert_eq!((t.stored_item, t.stored_amount), (3, count)),
            281 => assert_eq!(t.stored_amount, 1_200_033),
            _ => {}
        }
        if matches!(block, 264 | 265 | 270 | 274 | 278 | 280 | 282 | 412 | 414) {
            assert_eq!(t.config, [5, if block == 414 { 4 } else { 0 }, 0, 3]);
        }
        let mut sync = vec![];
        encode_dynamic_tile_sync(&mut sync, &t, &Default::default(), None).unwrap();
        let chunk = write_msav_building_chunk_for_version(&t, 13).unwrap();
        super::body_tests::assert_nested(block, &chunk);
        for body in [&sync[..], &chunk[5..]] {
            assert!(body.ends_with(&raw), "{block} tail changed");
        }
        let path =
            std::env::temp_dir().join(format!("oxide-cargo-{}-{block}.json", std::process::id()));
        std::fs::write(&path, serde_json::to_vec(&[&t]).unwrap()).unwrap();
        let loaded = load_tiles(&path, Some((64, 64))).unwrap();
        std::fs::remove_file(path).unwrap();
        let t = loaded
            .tiles
            .get(&t.position)
            .unwrap_or_else(|| panic!("block {block} missing"))
            .clone();
        let mut next = vec![];
        encode_dynamic_tile_sync(&mut next, &t, &Default::default(), None).unwrap();
        assert_eq!(next, sync, "{block} lost state across checkpoint");
        data.write_s(block).unwrap();
        data.write_i(count).unwrap();
        data.write_i(sync.len() as i32).unwrap();
        data.extend_from_slice(&sync);
        data.extend_from_slice(&chunk);
        records += 1;
    }
    assert_eq!(records, 22);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(dir).join("distribution.bin"), data).unwrap();
    }
}

#[test]
fn historical_distribution_schemas_do_not_leak_unparsed_bytes_into_config() {
    for (block, version, raw, config) in [
        (270, 0, vec![0xff], vec![0]),
        (270, 0, vec![7], vec![5, 0, 0, 7]),
        (414, 0, vec![4], vec![5, 4, 0, 4]),
        (264, 1, vec![0, 7, 0, 0, 0, 0, 0, 0, 0, 0], vec![5, 0, 0, 7]),
        (265, 2, vec![0xff, 0xff], vec![0]),
    ] {
        let mut tile = DynamicTile {
            block,
            ..Default::default()
        };
        apply_msav_building_tail_revision(&mut tile, &raw, version).unwrap();
        assert_eq!(tile.config, config);
    }
    for (block, raw) in [
        (271, vec![0, 0, 0, 0, 0, 0, 0, 0, 3]),
        (271, vec![0, 0, 0, 0, 127, 128, 0, 0, 0]),
        (272, vec![4]),
        (278, vec![0, 9]),
        (264, vec![0, 22]),
        (414, vec![0, 11]),
        (259, vec![0, 0, 0, 0, 127, 128, 0, 0]),
    ] {
        let mut t = DynamicTile {
            block,
            config: vec![0],
            ..Default::default()
        };
        assert!(
            apply_msav_building_tail_revision(&mut t, &raw, block_stats(block).revision).is_err()
        );
        assert_eq!(t.config, [0]);
    }
}
