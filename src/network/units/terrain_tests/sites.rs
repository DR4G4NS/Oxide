//! CommandAI checks the building under a position order, even if it is
//! friendly and the unit has no attack target. Keep the following points
//! queued so the first turn through the footprint still carries velocity.
use super::*;
use crate::network::buildings::construction::building_world_center;

fn place(world: &DynamicWorld, block: i16) -> (f32, f32) {
    let position = (26 << 16) | 20;
    let size = i32::from(crate::game::content::block_size(block));
    let low = -(size - 1) / 2;
    let mut occupied = Vec::new();
    for x in low..=size / 2 {
        for y in low..=size / 2 {
            let cell = ((26 + x) << 16) | (20 + y);
            occupied.push(cell);
            world.tile_footprint.insert(cell, position);
        }
    }
    world.tiles.insert(
        position,
        DynamicTile {
            block,
            position,
            occupied,
            team: 1,
            health: 1000.,
            ..Default::default()
        },
    );
    building_world_center(position, block)
}

#[test]
fn position_orders_coast_over_friendly_buildings_before_the_next_waypoint() {
    let mut data = Vec::new();
    let mut routes = 0;
    for block in [217, 346, 363] {
        let mut world = authority_world();
        world.floors.fill(33);
        let (cx, cy) = place(&world, block);
        for kind in [15, 21, 22, 24] {
            for dx in [-1.5, 7.5] {
                let id = spawn_unit_world(&world, kind, 1, 160., 160., 0.).unwrap();
                let mut order = fresh_command_order(id, 0);
                let points = [(cx + dx, cy + 0.75), (200., 235.), (92., 164.)];
                order.target_x = Some(points[0].0);
                order.target_y = Some(points[0].1);
                for (x, y) in &points[1..] {
                    order.queue.push(UnitOrderTarget {
                        kind: 0,
                        id: -1,
                        x: *x,
                        y: *y,
                    });
                }
                world.unit_orders.insert(id, order);
                data.write_s(block).unwrap();
                data.write_bool(false).unwrap();
                data.write_s(kind).unwrap();
                data.write_i(id).unwrap();
                data.write_s(33).unwrap();
                data.write_f(0.).unwrap();
                data.write_i(420).unwrap();
                for (x, y) in points {
                    data.write_f(x).unwrap();
                    data.write_f(y).unwrap();
                }
                let mut remaining = 3;
                for t in 1..=420 {
                    *world.game_state.simulation_time.write() = (1000 + t) as f32;
                    let mut u = world.enemies.get(&id).unwrap().clone();
                    if !apply_ordered_unit_movement(&world, &u, 1.) {
                        unit_orders::waypoint::idle(&world, &mut u, 1.);
                    }
                    let next = world.unit_orders.get(&id).map_or(0, |o| {
                        i32::from(unit_order_has_active_rts_target(&o)) + o.queue.len() as i32
                    });
                    assert!((remaining - 1..=remaining).contains(&next));
                    remaining = next;
                    let u = world.enemies.get(&id).unwrap();
                    for value in [1., u.x, u.y, u.velocity_x, u.velocity_y, u.rotation] {
                        assert!(value.is_finite());
                        data.write_f(value).unwrap();
                    }
                    data.write_i(next).unwrap();
                }
                assert!(
                    remaining < 3,
                    "{kind} still approaching {block} with offset {dx}"
                );
                world.enemies.remove(&id);
                world.unit_orders.remove(&id);
                routes += 1;
            }
        }
    }
    assert_eq!(routes, 24);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join("building-waypoints.bin"),
            data,
        )
        .unwrap();
    }
}
