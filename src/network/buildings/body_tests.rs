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
                };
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
        data.write_s(block).unwrap();
        data.write_i(sync.len() as i32).unwrap();
        data.extend_from_slice(&sync);
        data.extend_from_slice(&chunk);
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("block-bodies.bin"), data).unwrap();
    }
}
