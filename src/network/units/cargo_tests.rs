use super::{authority_tests::authority_world, *};
use crate::network::{
    codec::Writes, outbound::NOOP, simulation::simulate_payload_carriers, world::CarriedPayload,
};

#[test]
fn command_cargo_circuits_move_board_unload_and_repeat() {
    let mut data = vec![];
    let mut ticks = 0;
    let mut loaded = 0;
    let mut released = 0;
    for kind in [22, 23, 24, 52, 54] {
        for (command, dest) in [(6, 242.), (7, 215.), (8, 252.), (9, 252.), (9, 143.)] {
            let mut world = authority_world();
            world.floors.fill(33);
            let id = spawn_unit_world(&world, kind, 1, 76., 150., 15.).unwrap();
            let mut order = fresh_command_order(id, command);
            let mut start = (76., 150.);
            let end = (dest, 167.);
            if command != 9 {
                start = end;
            }
            order.target_x = Some(start.0);
            order.target_y = Some(start.1);
            if command == 9 {
                order.queue.push(UnitOrderTarget {
                    kind: 0,
                    id: -1,
                    x: end.0,
                    y: end.1,
                });
            }
            world.unit_orders.insert(id, order);
            data.write_s(kind).unwrap();
            data.write_i(id).unwrap();
            data.write_b(command).unwrap();
            data.write_f(dest).unwrap();
            if command == 8 {
                for _ in 0..3 {
                    let p = spawn_unit_world(&world, 0, 1, 76., 150., 0.).unwrap();
                    let (_, passenger) = world.enemies.remove(&p).unwrap();
                    world.unregister_unit_group(p);
                    world
                        .enemies
                        .get_mut(&id)
                        .unwrap()
                        .payloads
                        .push(CarriedPayload::Unit(passenger));
                }
            }
            let mut prev = if command == 8 { 3 } else { 0 };
            let mut clock = 1000.;
            let mut trips = 0;
            for tick in 0..960usize {
                let add = if command != 8 && tick % 225 == 0 {
                    3
                } else {
                    0
                };
                data.write_b(add).unwrap();
                for i in 0..add {
                    spawn_unit_world(&world, 0, 1, 76. + i as f32 * 2., 150. - i as f32, 0.)
                        .unwrap();
                }
                let dt = if dest == 143. {
                    [0.25, 1., 1.25, 0.5, 1.75, 2.][tick % 6]
                } else {
                    1.
                };
                clock += dt;
                *world.game_state.simulation_time.write() = clock;
                world
                    .game_state
                    .extras
                    .destruction
                    .lock()
                    .rand
                    .set_seed(10500 + tick as i64);
                crate::network::economy::payload::flight::tick(&world, dt);
                simulate_payload_carriers(&world, &NOOP, dt);
                let u = world.enemies.get(&id).unwrap().clone();
                let order = world.unit_orders.get(&id).unwrap();
                for value in [
                    dt,
                    u.x,
                    u.y,
                    u.velocity_x,
                    u.velocity_y,
                    u.rotation,
                    order.target_x.unwrap_or(-1.),
                    order.target_y.unwrap_or(-1.),
                    order.payload_cooldown,
                ] {
                    data.write_f(value).unwrap();
                }
                let onboard = u.payloads.len() as i32;
                data.write_i(onboard).unwrap();
                data.write_i(order.queue.len() as i32).unwrap();
                drop(order);
                for cargo in &u.payloads {
                    let CarriedPayload::Unit(p) = cargo else {
                        unreachable!()
                    };
                    data.write_f(p.x).unwrap();
                    data.write_f(p.y).unwrap();
                    data.write_f(p.rotation).unwrap();
                }
                let mut passengers = world
                    .enemies
                    .iter()
                    .filter(|p| p.id != id)
                    .map(|p| (p.x, p.y))
                    .collect::<Vec<_>>();
                passengers.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
                data.write_i(passengers.len() as i32).unwrap();
                for (x, y) in passengers {
                    data.write_f(x).unwrap();
                    data.write_f(y).unwrap();
                }
                loaded += (onboard - prev).max(0);
                released += (prev - onboard).max(0);
                if onboard < prev {
                    trips += 1;
                }
                prev = onboard;
                ticks += 1;
            }
            eprintln!("type {kind} cmd {command} dest={dest} unloaded={trips}");
        }
    }
    eprintln!("cargo ticks={ticks} loaded={loaded} released={released}");
    assert!(loaded > 70 && released > 70);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("carriers.bin"), data).unwrap();
    }
}

#[test]
fn boarding_retains_orders_filters_possession_and_restores_by_new_id() {
    let mut world = authority_world();
    world.floors.fill(33);
    let carrier = spawn_unit_world(&world, 22, 1, 128., 128., 0.).unwrap();
    let controlled = spawn_unit_world(&world, 0, 1, 128., 128., 0.).unwrap();
    let passenger = spawn_unit_world(&world, 0, 1, 134., 129., 0.).unwrap();
    world.enemies.get_mut(&controlled).unwrap().authority = UnitAuthority::Player { player_id: 17 };
    let mut active = fresh_command_order(passenger, 0);
    active.stances = 1 << 3;
    active.target_x = Some(112.);
    active.target_y = Some(96.);
    active.queue.push(UnitOrderTarget {
        kind: 0,
        id: -1,
        x: 200.,
        y: 230.,
    });
    world.unit_orders.insert(passenger, active);
    world
        .unit_orders
        .insert(carrier, fresh_command_order(carrier, 6));
    assert!(simulate_payload_carriers(&world, &NOOP, 1.));
    assert!(world.enemies.contains_key(&controlled));
    assert!(!world.enemies.contains_key(&passenger));
    assert!(!world.unit_orders.contains_key(&passenger));
    assert_eq!(world.enemies.get(&carrier).unwrap().payloads.len(), 1);
    world.unit_orders.get_mut(&carrier).unwrap().command = 8;
    simulate_payload_carriers(&world, &NOOP, 1.);
    let new_id = world
        .active_unit_ids()
        .into_iter()
        .find(|&id| id != controlled && id != carrier)
        .unwrap();
    assert_ne!(new_id, passenger);
    let restored = world.unit_orders.get(&new_id).unwrap();
    assert_eq!(restored.unit_id, new_id);
    assert_eq!(
        (restored.target_x, restored.target_y),
        (Some(112.), Some(96.))
    );
    assert_eq!(restored.stances, 1 << 3);
    assert_eq!(restored.queue.len(), 1);
    assert_eq!((restored.queue[0].x, restored.queue[0].y), (200., 230.));
}

#[test]
fn loop_unload_waits_for_clear_ground_then_advances_once() {
    let mut world = authority_world();
    world.floors.fill(33);
    let pos = (16 << 16) | 16;
    let id = spawn_unit_world(&world, 22, 1, 128., 128., 0.).unwrap();
    for _ in 0..3 {
        let p = spawn_unit_world(&world, 0, 1, 128., 128., 0.).unwrap();
        let (_, passenger) = world.enemies.remove(&p).unwrap();
        world.unregister_unit_group(p);
        world
            .enemies
            .get_mut(&id)
            .unwrap()
            .payloads
            .push(CarriedPayload::Unit(passenger));
    }
    let mut order = fresh_command_order(id, 9);
    order.target_x = Some(128.);
    order.target_y = Some(128.);
    order.queue.push(UnitOrderTarget {
        kind: 0,
        id: -1,
        x: 240.,
        y: 160.,
    });
    world.unit_orders.insert(id, order);
    world.tiles.insert(
        pos,
        crate::network::world::DynamicTile {
            position: pos,
            team: 1,
            block: 216,
            occupied: vec![pos],
            ..Default::default()
        },
    );
    simulate_payload_carriers(&world, &NOOP, 1.);
    assert_eq!(world.enemies.get(&id).unwrap().payloads.len(), 3);
    assert_eq!(world.unit_orders.get(&id).unwrap().target_x, Some(128.));
    assert_eq!(world.unit_orders.get(&id).unwrap().payload_cooldown, 0.);
    world.tiles.remove(&pos);
    simulate_payload_carriers(&world, &NOOP, 1.);
    assert!(world.enemies.get(&id).unwrap().payloads.is_empty());
    let order = world.unit_orders.get(&id).unwrap();
    assert_eq!(order.payload_cooldown, 60.);
    assert_eq!(order.target_x, Some(240.));
    assert_eq!(order.queue.len(), 1);
    assert_eq!((order.queue[0].x, order.queue[0].y), (128., 128.));
}

mod defense;
mod slots;
