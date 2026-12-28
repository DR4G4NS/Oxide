//! Move map buildings through a live unit's hold. The original template
//! remains in memory during every drop, save and rejoin.
use super::*;
use crate::network::{
    buildings::construction::{effective_block, initialize_proximity},
    economy::payload::{drop_last, pickup_underneath},
    units::spawn_unit_world,
};

const LANDING: i32 = (32 << 16) | 94;
const OBSTACLE: i16 = 217;

fn preplaced(w: &mut DynamicWorld, position: i32, block: i16) -> Vec<i32> {
    let occupied = block_footprint(w, position, block).unwrap();
    let health = crate::game::content::block_health(block);
    for &cell in &occupied {
        let i = ((cell & 0xffff) * w.width + (cell >> 16)) as usize;
        w.base_blocks[i] = block;
        w.base_centers[i] = cell == position;
    }
    let b = BaseBuildingState {
        position,
        block,
        team: 1,
        health,
        occupied: occupied.clone(),
        inventory: vec![],
    };
    w.base_buildings.insert(position, b.clone());
    w.base_building_templates.push(b);
    w.tiles.insert(
        position,
        DynamicTile {
            position,
            block,
            team: 1,
            health,
            occupied: occupied.clone(),
            config: vec![0],
            ..Default::default()
        },
    );
    occupied
}

fn carrier_checkpoint(w: &DynamicWorld) {
    let saved = checkpoint_roundtrip(w, "carrier");
    apply_loaded_tiles(w, &saved);
    initialize_proximity(w);
    w.enemies.clear();
    for unit in saved.enemies {
        w.enemies.insert(unit.id, unit);
    }
}

fn inspect_drop(w: &DynamicWorld, data: &mut Vec<u8>, cells: &[i32]) -> usize {
    let (bytes, _) = crate::engine::save_io::network_map(w).unwrap();
    let map =
        crate::engine::world_stream::read_network_map(&mut std::io::Cursor::new(bytes.as_slice()))
            .unwrap();
    let mut errors = 0;
    for &p in cells {
        let i = ((p & 0xffff) * w.width + (p >> 16)) as usize;
        let block = effective_block(w, p);
        let origin = w.tile_footprint.get(&p).map_or(-1, |v| *v);
        let stream = map.blocks[i];
        data.write_s(block).unwrap();
        data.write_i(origin).unwrap();
        data.write_s(stream).unwrap();
        errors += usize::from(block != stream || (block == 0) != (origin == -1));
    }
    errors
}

#[test]
fn moving_map_buildings_survives_restart_in_transit_and_reuses_removed_cells() {
    let mut data = vec![];
    let mut errors = 0;
    for block in [216, 217, 245, 257, 266, 306, 307, 345, 346, 349] {
        let (mut world, ..) = setup();
        let w = Arc::get_mut(&mut world).unwrap();
        w.width = 56;
        w.height = 112;
        w.base_blocks = vec![0; 56 * 112];
        w.base_centers = vec![false; 56 * 112];
        w.floors = vec![33; 56 * 112];
        w.overlays = vec![0; 56 * 112];
        w.tile_data.clear();
        w.tile_extras.clear();
        let mut cells = preplaced(w, ORIGIN, block);
        cells.extend(preplaced(w, LANDING, OBSTACLE));
        cells.extend(block_footprint(w, LANDING, block).unwrap());
        cells.sort_unstable();
        cells.dedup();
        index_world(w);
        initialize_proximity(w);
        let id = spawn_unit_world(w, 24, 1, 352., 832., 0.).unwrap();
        data.write_s(block).unwrap();
        data.write_i(cells.len() as i32).unwrap();
        for &p in &cells {
            data.write_i(p).unwrap();
        }
        let offset = if crate::game::content::block_size(block).is_multiple_of(2) {
            4.
        } else {
            0.
        };
        let mut placed = 0;
        for (step, p) in [
            (0, ORIGIN),
            (1, ORIGIN),
            (2, ORIGIN),
            (3, LANDING),
            (4, LANDING),
            (2, LANDING),
            (3, LANDING),
            (2, LANDING),
            (1, LANDING),
            (2, LANDING),
            (3, ORIGIN),
            (2, ORIGIN),
        ] {
            let unit = {
                let mut u = w.enemies.get_mut(&id).unwrap();
                u.x = (p >> 16) as f32 * 8. + offset;
                u.y = (p & 0xffff) as f32 * 8. + offset;
                u.clone()
            };
            let ok = match step {
                0 => true,
                1 => pickup_underneath(w, id, false).is_some(),
                2 => {
                    carrier_checkpoint(w);
                    true
                }
                3 => {
                    let dropped = drop_last(w, &unit).is_some_and(|r| r.dropped);
                    placed += i32::from(dropped);
                    dropped
                }
                4 => damage_building(w, p, 10000.) == Some((true, 0.)),
                _ => unreachable!(),
            };
            data.write_bool(ok).unwrap();
            data.write_b(w.enemies.get(&id).unwrap().payloads.len() as u8)
                .unwrap();
            errors += inspect_drop(w, &mut data, &cells);
        }
        if placed != 2 || effective_block(w, ORIGIN) != block || effective_block(w, LANDING) != 0 {
            errors += 1;
            eprintln!(
                "block {block}, placed {placed}, origin {}, landing {}",
                effective_block(w, ORIGIN),
                effective_block(w, LANDING)
            );
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_CARRY_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("relocation.bin"), data).unwrap();
    }
    assert_eq!(errors, 0);
}
