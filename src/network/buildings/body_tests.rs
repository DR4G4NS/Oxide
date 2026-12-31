use super::snapshot::{build_payload_version, encode_dynamic_tile_sync};
use crate::engine::save_io::write_msav_building_chunk_for_version;
use crate::game::content::{block_health, block_stats};
use crate::network::{codec::Writes, world::DynamicTile};

#[test]
fn initialized_buildings_consume_the_complete_sync_and_msav_body() {
    let mut data = Vec::new();
    let mut count = 0;
    for block in 0..447 {
        if !block_stats(block).has_building {
            continue;
        }
        for (extra, enabled) in [(false, true), (true, true), (false, false)] {
            let mut tile = DynamicTile {
                position: (16 << 16) | 16,
                block,
                team: 1,
                enabled,
                health: block_health(block),
                config: vec![0],
                ..DynamicTile::default()
            };
            if extra {
                tile.modifiers = crate::game::building::BuildingModifiers {
                    time_scale: 1.75,
                    remaining_ticks: 17.25,
                    disabled_by: Some((2 << 16) | 2),
                    visible_flags: (1 << 63) | 0x402,
                    ..Default::default()
                };
            }
            // This probe explicitly invokes Building.updateConsumption,
            // including on each storage block as a held BuildPayload.
            if matches!(block, 306 | 307 | 345..=348) {
                super::payload_production::sample_storage(&mut tile);
            }
            data.write_s(block).unwrap();
            data.write_bool(super::snapshot::is_batch_snapshot_supported(block))
                .unwrap();
            data.write_b(build_payload_version(block)).unwrap();
            let mut sync = Vec::new();
            if let Err(e) = encode_dynamic_tile_sync(&mut sync, &tile, &Default::default(), None) {
                panic!("sync {block}: {e}");
            }
            let chunk = write_msav_building_chunk_for_version(&tile, 13).unwrap();
            let loaded = assert_nested(block, &chunk);
            assert_eq!(
                loaded.modifiers.storage_efficiency,
                tile.modifiers.storage_efficiency
            );
            assert_eq!(loaded.modifiers.visible_flags, tile.modifiers.visible_flags);
            assert_eq!(loaded.modifiers.disabled_by, tile.modifiers.disabled_by);
            assert_eq!(loaded.modifiers.time_scale, tile.modifiers.time_scale);
            data.write_i(sync.len() as i32).unwrap();
            data.extend_from_slice(&sync);
            data.extend_from_slice(&chunk);
            count += 1;
        }
    }
    assert_eq!(count, 846);
    // Unsampled legacy turrets must take the same first consumption
    // decision as a running building, including optional coolant.
    for (block, energy) in [
        (263, 0.5),
        (284, 0.75),
        (349, 1.),
        (353, 1.),
        (354, 0.75),
        (366, 0.8),
    ] {
        let mut t = DynamicTile {
            block,
            team: 1,
            position: (16 << 16) | 16,
            health: block_health(block),
            power_stored: if block_stats(block).has_power {
                energy
            } else {
                0.
            },
            ..Default::default()
        };
        match block {
            263 => {
                t.config = vec![7, 0, 0, 0, 6, 0, 0, 0, 0];
                t.stored_item = 3;
                t.stored_amount = 2;
            }
            284 | 353 => {
                t.stored_liquid = 0;
                t.liquid_amount = 12.5;
            }
            349 => {
                t.stored_item = 0;
                t.ammo_units = 6.;
                t.production_progress = 10.;
            }
            354 => t.production_progress = 20.,
            366 => t.production_progress = 60.,
            _ => unreachable!(),
        }
        let mut sync = vec![];
        encode_dynamic_tile_sync(
            &mut sync,
            &t,
            &std::collections::HashMap::from([(t.position, energy)]),
            None,
        )
        .unwrap();
        let chunk = write_msav_building_chunk_for_version(&t, 13).unwrap();
        assert_eq!(&chunk[5..], sync);
        assert_nested(block, &chunk);
        data.write_s(block).unwrap();
        data.write_i(sync.len() as i32).unwrap();
        data.extend_from_slice(&sync);
        data.extend_from_slice(&chunk);
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("block-bodies.bin"), data).unwrap();
    }
}

pub(super) fn assert_nested(block: i16, chunk: &[u8]) -> DynamicTile {
    use crate::network::{
        codec::Reads, units::controller::write_carried_payload, world::CarriedPayload,
    };
    let mut raw = vec![1, 1];
    raw.write_s(block).unwrap();
    raw.extend_from_slice(&chunk[4..]);
    let end = raw.len();
    raw.write_i(0x34567801).unwrap();
    let mut input = std::io::Cursor::new(raw.as_slice());
    let payload = crate::engine::save_io::read_carried_payload(&mut input)
        .unwrap_or_else(|e| panic!("embedded {block}: {e}"))
        .unwrap();
    assert_eq!(input.position() as usize, end, "boundary of block {block}");
    assert_eq!(input.read_i().unwrap(), 0x34567801);
    let mut next = Vec::new();
    write_carried_payload(&mut next, &payload).unwrap();
    assert_eq!(next, raw[..end], "re-encoding block {block}");
    let CarriedPayload::Build(body) = payload else {
        unreachable!()
    };
    body.tile
}

#[test]
fn nested_buildings_preserve_unframed_cargo_and_reject_truncation() {
    use crate::{
        engine::save_io::read_carried_payload,
        network::{
            units::controller::write_carried_payload,
            world::{CarriedBuildPayload, CarriedPayload},
        },
    };
    use std::io::Cursor;
    let mut cargo = None;
    let mut data = vec![];
    for (index, block) in [271, 399, 402, 404, 393, 396, 408, 416, 398]
        .into_iter()
        .enumerate()
    {
        let mut tile = DynamicTile {
            block,
            team: 1,
            health: block_health(block),
            payload: cargo.take(),
            payload_rotation: 112.25,
            ..Default::default()
        };
        match block {
            271 => {
                tile.inventory = vec![(3, 19), (7, 24)];
                tile.mass_driver_rotation = 175.25;
            }
            399 => {
                tile.config = vec![5, 6, 0, 43];
                tile.stored_amount = 3;
                tile.payload_progress = 17.5;
            }
            402 => {
                tile.config = vec![7, 0, 0, 0, 9, 0, 0, 0, 6];
            }
            404 => {
                tile.payload_progress = 0.625;
                tile.payload_accum = vec![0.5, 0.75, 1.];
            }
            393 => {
                tile.payload_inventory = vec![(38, 2), (216, 5)];
            }
            408 => tile.production_progress = 1.,
            416 => tile.config = vec![5, 1, 0, 216],
            _ => {}
        }
        let payload = CarriedPayload::Build(CarriedBuildPayload {
            tile,
            version: 0,
            sync: Vec::new(),
        });
        let mut raw = Vec::new();
        write_carried_payload(&mut raw, &payload).unwrap();
        if index == 8 {
            assert!(read_carried_payload(&mut Cursor::new(&raw)).is_err());
            break;
        }
        let mut with_suffix = raw.clone();
        with_suffix.write_i(0x34567801).unwrap();
        let mut input = Cursor::new(&with_suffix);
        let decoded = read_carried_payload(&mut input).unwrap().unwrap();
        assert_eq!(input.position() as usize, raw.len());
        let mut next = Vec::new();
        write_carried_payload(&mut next, &decoded).unwrap();
        assert_eq!(next, raw);
        let CarriedPayload::Build(b) = &decoded else {
            unreachable!()
        };
        if block == 271 {
            assert_eq!(b.tile.inventory, [(3, 19), (7, 24)]);
        }
        if block == 399 {
            assert_eq!(b.tile.config, [5, 6, 0, 43]);
        }
        if block == 404 {
            assert_eq!(b.tile.payload_accum, [0.5, 0.75, 1.]);
        }
        if block == 393 {
            assert_eq!(b.tile.payload_inventory, [(38, 2), (216, 5)]);
        }
        if index == 7 {
            for len in 0..raw.len() {
                assert!(
                    read_carried_payload(&mut Cursor::new(&raw[..len])).is_err(),
                    "accepted {len}/{}",
                    raw.len()
                );
            }
        }
        data.extend_from_slice(&with_suffix);
        cargo = Some(Box::new(decoded));
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("nested.bin"), data).unwrap();
    }
}
