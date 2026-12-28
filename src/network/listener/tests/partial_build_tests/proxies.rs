//! A fresh structure can occupy one tile of a larger map building's ruins.
use super::*;
use crate::network::{
    buildings::construction::{
        base_block, block_footprint, dynamic_at, index_world, network_template_with_plans,
        rebuild_footprints,
    },
    combat::enemy::damage_building,
    wire::persistence::apply_loaded_tiles,
};

fn sample_footprint_cells(buf: &mut Vec<u8>, world: &DynamicWorld, cells: &[i32]) -> usize {
    let (bytes, _) = crate::engine::save_io::network_map(world).unwrap();
    let mut input = std::io::Cursor::new(bytes.as_slice());
    let map = crate::engine::world_stream::read_network_map(&mut input).unwrap();
    assert_eq!(input.position() as usize, bytes.len());
    use crate::network::{
        combat::enemy::{build_control_costs, NavigationClass, NO_PATH},
        units::{mining::nearest_mineable_ore, terrain::solid_tile},
    };
    let costs = build_control_costs(world, NavigationClass::Ground, 1);
    let ore = nearest_mineable_ore(world, 352., 832., 0).map(|p| p.0);
    let mut errors = 0;
    for &cell in cells {
        let index = (cell >> 16) + (cell as u16 as i32) * world.width;
        let live = dynamic_at(world, cell);
        let block = live
            .as_ref()
            .map_or_else(|| base_block(world, cell), |t| t.block);
        let link = world.tile_footprint.get(&cell).map_or(-1, |p| *p);
        let stream = map.blocks[index as usize];
        buf.write_s(block).unwrap();
        buf.write_i(link).unwrap();
        buf.write_s(stream).unwrap();
        let solid = solid_tile(world, cell >> 16, cell as u16 as i32);
        let impassable = costs.terrain[index as usize] == NO_PATH;
        buf.write_b(u8::from(solid)).unwrap();
        buf.write_b(u8::from(impassable)).unwrap();
        buf.write_b(u8::from(Some(cell) == ore)).unwrap();
        errors += usize::from(
            block != stream
                || (block == 0) != (link == -1)
                || solid != impassable
                || solid != (block != 0),
        );
    }
    errors
}

fn restore_vacancy_checkpoint(world: &DynamicWorld) {
    let loaded = checkpoint_roundtrip(world, "vacated-footprint");
    apply_loaded_tiles(world, &loaded);
    assert!(world.strategy.indexed_deletions.read().is_some());
}

#[test]
fn smaller_builds_leave_destroyed_template_cells_empty_across_reloads() {
    let admin = test_admin();
    let mut data = vec![];
    let mut errors = 0;
    for old in [217, 232, 233] {
        for reverse in [false, true] {
            for instant in [false, true] {
                let (mut world, mut owner, mut wall, mut remove) = setup();
                let w = Arc::get_mut(&mut world).unwrap();
                let cells = block_footprint(w, ORIGIN, old).unwrap();
                let edge = *cells.iter().max().unwrap();
                let mut order = [ORIGIN, edge];
                if reverse {
                    order.reverse();
                }
                w.width = 56;
                w.height = 112;
                w.base_blocks = vec![0; 56 * 112];
                w.base_centers = vec![false; 56 * 112];
                w.floors = vec![33; 56 * 112];
                w.overlays = vec![0; 56 * 112];
                w.tile_data.clear();
                w.tile_extras.clear();
                for &p in &cells {
                    let i = ((p as u16 as i32) * w.width + (p >> 16)) as usize;
                    w.base_blocks[i] = old;
                    w.base_centers[i] = p == ORIGIN;
                    w.floors[i] = 33;
                    if p == edge {
                        w.overlays[i] = 167;
                    }
                }
                let health = crate::game::content::block_health(old);
                let base = BaseBuildingState {
                    position: ORIGIN,
                    block: old,
                    team: 1,
                    health,
                    occupied: cells.clone(),
                    inventory: vec![],
                };
                w.base_buildings.insert(ORIGIN, base.clone());
                w.base_building_templates.push(base);
                w.tiles.insert(
                    ORIGIN,
                    DynamicTile {
                        block: old,
                        health,
                        team: 1,
                        position: ORIGIN,
                        occupied: cells.clone(),
                        ..Default::default()
                    },
                );
                index_world(w);
                wall.block = 216;
                let events = Events::default();
                data.write_s(old).unwrap();
                data.write_b(u8::from(instant)).unwrap();
                data.write_i(order[0]).unwrap();
                data.write_i(order[1]).unwrap();
                data.write_i(cells.len() as i32).unwrap();
                for &cell in &cells {
                    data.write_i(cell).unwrap();
                }
                errors += sample_footprint_cells(&mut data, &world, &cells);
                assert_eq!(
                    damage_building(&world, ORIGIN, health + 1.),
                    Some((true, 0.))
                );
                errors += sample_footprint_cells(&mut data, &world, &cells);
                // This destruction queues an unconfigured legacy tile.
                // The complete world transfer must still decode its plans.
                network_template_with_plans(&world).unwrap();
                for pos in order {
                    wall.position = pos;
                    world.wave_rules.write().instant_build = instant;
                    world.wave_rules.write().infinite_resources = instant;
                    apply_build_plans(
                        &mut owner,
                        std::slice::from_ref(&wall),
                        &world,
                        &events,
                        &admin,
                        true,
                    )
                    .unwrap();
                    errors += sample_footprint_cells(&mut data, &world, &cells);
                    if !instant {
                        assert_eq!(world.tiles.get(&pos).unwrap().block, 5);
                        world.wave_rules.write().infinite_resources = true;
                        simulate_constructions(&world, &events, 1.);
                    }
                    assert_eq!(world.tiles.get(&pos).unwrap().block, 216);
                    errors += sample_footprint_cells(&mut data, &world, &cells);
                    restore_vacancy_checkpoint(&world);
                    errors += sample_footprint_cells(&mut data, &world, &cells);
                }
                for pos in order {
                    remove.position = pos;
                    apply_build_plans(
                        &mut owner,
                        std::slice::from_ref(&remove),
                        &world,
                        &events,
                        &admin,
                        true,
                    )
                    .unwrap();
                    assert!(world.pending_breaks.is_empty());
                    errors += sample_footprint_cells(&mut data, &world, &cells);
                }
                restore_vacancy_checkpoint(&world);
                errors += sample_footprint_cells(&mut data, &world, &cells);
            }
        }
    }
    fixture("vacated-footprint.bin", &data);
    assert_eq!(errors, 0, "collision grid, origin links and join map");
}

#[test]
fn construction_solidity_includes_the_previous_block_while_units_cross_a_site() {
    use crate::game::content::{block_size, block_stats, BLOCK_COUNT};
    use crate::network::{
        buildings::construction::construct_block_id,
        units::{collision::slide, terrain::solid_tile},
    };
    let (mut world, _, _, _) = setup();
    let w = Arc::get_mut(&mut world).unwrap();
    w.base_blocks.fill(0);
    w.floors.fill(33);
    let mut data = vec![];
    let mut blocks = 0;
    let mut sites = 0;
    let mut solid = 0;
    for current in (21..BLOCK_COUNT as i16).filter(|&b| block_stats(b).has_building) {
        blocks += 1;
        let size = block_size(current);
        let previous: &[i16] = match size {
            1 => &[0, 216, 228],
            2 => &[0, 217, 229],
            3 => &[0, 232],
            4 => &[0, 233],
            _ => &[0],
        };
        for &old in previous {
            let occupied = block_footprint(w, ORIGIN, current).unwrap();
            let start = occupied.iter().map(|&p| p >> 16).min().unwrap() as f32 * 8. - 20.;
            w.tiles.insert(
                ORIGIN,
                DynamicTile {
                    position: ORIGIN,
                    block: construct_block_id(current),
                    team: 1,
                    health: 1.,
                    occupied,
                    stored_item: old,
                    stored_amount: current.into(),
                    ..Default::default()
                },
            );
            rebuild_footprints(w);
            let blocked = solid_tile(w, 44, 104);
            sites += 1;
            solid += usize::from(blocked);
            data.write_s(current).unwrap();
            data.write_s(old).unwrap();
            data.write_b(u8::from(blocked)).unwrap();
            for (kind, height) in [(0, 0.), (5, 0.), (5, 0.09), (15, 1.), (38, 0.), (56, 0.)] {
                let u = EnemyUnit {
                    unit_type: kind,
                    x: start,
                    y: 832.,
                    elevation: height,
                    team: 1,
                    ..Default::default()
                };
                let (end_x, end_y) = slide(w, &u, 40., 0.);
                data.write_s(kind).unwrap();
                for f in [height, start, end_x, end_y] {
                    data.write_f(f).unwrap();
                }
            }
        }
    }
    assert_eq!((blocks, sites, solid), (266, 658, 569));
    fixture("construction-solidity.bin", &data);
}

mod pickup;
