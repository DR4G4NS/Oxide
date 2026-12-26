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
        for extra in [false, true] {
            let mut tile = DynamicTile {
                position: (16 << 16) | 16,
                block,
                team: 1,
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
    assert_eq!(count, 564);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("block-bodies.bin"), data).unwrap();
    }
}
