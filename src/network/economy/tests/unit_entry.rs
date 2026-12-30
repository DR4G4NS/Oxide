use super::*;
use crate::network::{
    codec::Writes,
    outbound::NOOP,
    units::{fresh_command_order, spawn_unit_world},
};

fn setup(block: i16) -> DynamicWorld {
    let mut world = erekir_test_world();
    world.floors.fill(33);
    let pos = (20 << 16) | 20;
    let mut tile = erekir_tile(pos, block, 0);
    tile.occupied =
        crate::network::buildings::construction::block_footprint(&world, pos, block).unwrap();
    for &p in &tile.occupied {
        world.tile_footprint.insert(p, pos);
    }
    world.tiles.insert(pos, tile);
    world
}

fn trace(name: &str, data: Vec<u8>) {
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join(name), data).unwrap();
    }
}

#[test]
fn direct_entry_compares_every_payload_building_and_unit_at_range_boundaries() {
    let mut data = vec![];
    let mut entered = 0;
    let mut total = 0;
    let pos = (20 << 16) | 20;
    for block in (377..=383)
        .chain(386..=396)
        .chain(398..=405)
        .chain([408, 409, 417])
    {
        let world = setup(block);
        let initial = world.tiles.get(&pos).unwrap().clone();
        let r = f32::from(crate::game::content::block_size(block)) * 4.;
        data.write_s(block).unwrap();
        for kind in 0..crate::game::unit_types::UNIT_COUNT as i16 {
            let limit = r * 1.4 + crate::network::combat::unit_hit_size(kind) * 0.5;
            let points = [
                (0., 0.),
                (r - 0.01, r - 0.01),
                (r, 0.),
                (-r, 0.),
                (-r - 0.01, 0.),
                (0., r + 0.1),
                (limit - 0.01, 0.),
                (limit, 0.),
                (limit + 0.01, 0.),
                (-limit, 0.),
                (limit * 0.7, -limit * 0.7),
                (limit * 0.71, limit * 0.71),
            ];
            // The same six types also occur as ordinary AI units.
            for spawned in [false, true]
                .into_iter()
                .filter(|flag| !flag || is_core_ship_type(kind))
            {
                for (dx, dy) in points {
                    let (x, y) = (160. + dx, 160. + dy);
                    let id = spawn_unit_world(&world, kind, 1, x, y, 12.).unwrap();
                    world.enemies.get_mut(&id).unwrap().spawned_by_core = spawned;
                    let mut order = fresh_command_order(id, 5);
                    order.target_x = Some(160.);
                    order.target_y = Some(160.);
                    world.unit_orders.insert(id, order);
                    let ok = simulate_unit_payload_entries(&world, &NOOP, 1.);
                    if ok {
                        assert!(!world.enemies.contains_key(&id));
                        assert!(!world.unit_orders.contains_key(&id));
                        let original = world.tiles.insert(pos, initial.clone()).unwrap();
                        let Some(CarriedPayload::Unit(u)) = original.payload.as_deref() else {
                            panic!("no passenger in {block}")
                        };
                        assert_eq!(u.unit_type, kind);
                        assert_eq!(u.stored_order.as_deref().unwrap().command, 0);
                        entered += 1;
                    } else {
                        world.enemies.remove(&id).unwrap();
                        world.unit_orders.remove(&id);
                        world.unregister_unit_group(id);
                    }
                    data.write_f(x).unwrap();
                    data.write_f(y).unwrap();
                    data.write_bool(ok).unwrap();
                    total += 1;
                }
            }
        }
    }
    eprintln!("direct entry tests={total} entered={entered}");
    assert!(entered > 1000);
    trace("entry.bin", data);
}
#[test]
fn moving_entry_matches_flight_boost_and_direct_ground_approaches() {
    let data = entry_routes(false);
    let legacy = entry_routes(true);
    assert!(
        data == legacy,
        "legacy receiver diverges from snapped position at byte {:?}",
        data.iter().zip(&legacy).position(|(a, b)| a != b)
    );
    trace("entry-routes.bin", data);
}

fn entry_routes(legacy: bool) -> Vec<u8> {
    use crate::network::{
        decoders::{apply_command_units, CommandUnitsRequest},
        simulation::simulate_unit_elevation,
        units::unit_orders::drive_order,
    };
    let mut data = vec![];
    let mut total = 0;
    for (kind, block, start) in [
        (0, 398, 56.),
        (0, 399, 56.),
        (0, 400, 56.),
        (0, 401, 56.),
        (15, 380, 56.),
        (20, 380, 56.),
        (21, 381, 56.),
        (22, 382, 56.),
        (0, 417, 56.),
        (15, 402, 56.),
        (15, 404, 56.),
        (15, 405, 56.),
        (20, 417, 56.),
        (5, 380, 56.),
        (5, 398, 56.),
        (5, 402, 56.),
        (0, 380, 56.),
        (0, 398, 160.),
        (15, 398, 160.),
        (5, 398, 160.),
        (0, 380, 144.),
        (20, 380, 147.),
    ] {
        let world = setup(block);
        let id = spawn_unit_world(&world, kind, 1, start, 160., 175.).unwrap();
        let pos = (20 << 16) | 20;
        world.unit_orders.insert(id, fresh_command_order(id, 5));
        assert!(apply_command_units(
            &world,
            &CommandUnitsRequest {
                unit_ids: vec![id],
                build_target: -1,
                unit_target_type: 0,
                unit_target_id: 0,
                pos_x: 157.,
                pos_y: 161.,
                queue_command: false,
                final_batch: true
            }
        ));
        assert_eq!(world.unit_orders.get(&id).unwrap().target_x, Some(160.));
        if legacy {
            // Checkpoints can still carry the friendly building ID.
            let mut order = world.unit_orders.get_mut(&id).unwrap();
            order.target_kind = 1;
            order.target_id = pos;
        }
        data.write_s(kind).unwrap();
        data.write_s(block).unwrap();
        data.write_i(id).unwrap();
        data.write_f(start).unwrap();
        let mut transferred = false;
        for tick in 1..=900 {
            *world.game_state.simulation_time.write() = 1000. + tick as f32;
            let u = world.enemies.get(&id).unwrap().clone();
            assert!(drive_order(&world, &NOOP, &u, 1.));
            simulate_unit_elevation(&world, 1.);
            if tick == 1 {
                crate::network::combat::checkpoint::replay::interrupt(&world);
            }
            total += 1;
            let Some(u) = world.enemies.get(&id) else {
                assert!(world.tiles.get(&pos).unwrap().payload.is_some());
                assert!(!world.unit_orders.contains_key(&id));
                data.write_bool(true).unwrap();
                transferred = true;
                break;
            };
            data.write_bool(false).unwrap();
            for v in [
                u.x,
                u.y,
                u.velocity_x,
                u.velocity_y,
                u.rotation,
                u.elevation,
            ] {
                data.write_f(v).unwrap();
            }
        }
        assert!(
            transferred,
            "unit {kind} start={start} -> {block} last={:?}",
            world
                .enemies
                .get(&id)
                .map(|u| (u.x, u.y, u.velocity_x, u.velocity_y))
        );
    }
    assert_eq!(total, 1907);
    data
}
mod freight;
mod leases;
mod logic;
mod nested;
