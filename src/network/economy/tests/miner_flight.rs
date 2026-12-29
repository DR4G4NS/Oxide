use super::*;
use crate::network::{
    codec::Writes,
    outbound::NOOP,
    simulation::{campaign, simulate_support_units, simulate_unit_elevation},
    units::{fresh_command_order, mining::advance_mining_transfers},
};

fn travel(data: &mut Vec<u8>, kind: i16, near: bool) -> i32 {
    let mut world = erekir_test_world();
    world.width = 96;
    world.height = 96;
    world.floors = vec![33; 96 * 96];
    world.base_blocks = vec![0; 96 * 96];
    world.base_centers = vec![false; 96 * 96];
    world.overlays = vec![0; 96 * 96];
    let (ox, oy) = if near { (36, 26) } else { (76, 65) };
    world.overlays[oy * 96 + ox] = 168;
    *world.game_state.core_items.write() = vec![0; 22];
    campaign::test_base(&world, "serpulo-170");
    let id = 5000 + i32::from(kind);
    let mut body = ground_unit_on_tile(id, kind, (20 << 16) | 20, 100., 1.);
    if matches!(kind, 6 | 7) {
        body.elevation = 0.;
    }
    body.team = 1;
    body.x = 170.;
    body.y = 192.;
    body.rotation = 110.;
    world.enemies.insert(id, body);
    world.unit_orders.insert(id, fresh_command_order(id, 4));
    data.write_s(kind).unwrap();
    data.write_i(((ox << 16) | oy) as i32).unwrap();
    let mut delivered = 0;
    let mut trips = 0;
    let mut dug = 0;
    let mut time = 1000.;
    let mut interrupted = 0;
    for tick in 1..=2880 {
        let dt = if near {
            [0.5f32, 1.25, 1.75, 1., 1.][tick % 5]
        } else {
            1.
        };
        time += dt;
        *world.game_state.simulation_time.write() = time;
        data.write_f(dt).unwrap();
        // Resume with a beam selected, a delayed item still in flight
        // and a partially elapsed retarget timer. The JAR never stops.
        if matches!(tick, 3 | 2701)
            || (interrupted == 1
                && !world
                    .game_state
                    .extras
                    .pending_mined_items
                    .lock()
                    .is_empty())
        {
            crate::network::combat::checkpoint::replay::interrupt(&world);
            interrupted += 1;
        }
        advance_mining_transfers(&world, dt);
        simulate_support_units(&world, &NOOP, dt);
        simulate_unit_elevation(&world, dt);
        let unit = world.enemies.get(&id).unwrap().clone();
        let mine = world.mono_mining_targets.get(&id).unwrap().mine_tile;
        data.write_i(mine.unwrap_or(-1)).unwrap();
        for v in [
            unit.x,
            unit.y,
            unit.velocity_x,
            unit.velocity_y,
            unit.rotation,
            unit.mine_progress,
            unit.elevation,
        ] {
            data.write_f(v).unwrap();
        }
        let carried = inventory_count(&unit.items, 1);
        let stock = world.game_state.core_items.read()[1];
        data.write_i(carried).unwrap();
        crate::network::units::unit_fields::record_item_sensors(data, &world, &unit);
        data.write_i(stock).unwrap();
        campaign::record_deltas(&world, data, 1);
        if mine.is_some() {
            dug += 1;
        }
        if stock > delivered {
            trips += 1;
        }
        delivered = stock;
    }
    eprintln!("miner {kind} near {near} dug {dug} trips {trips} items {delivered}");
    assert_eq!(interrupted, 3);
    assert!(dug > 200 && trips > 0 && delivered > 0);
    delivered
}

#[test]
fn miner_flight_to_distant_and_nearby_ore_matches_entire_pickup_and_return_cycles() {
    let mut data = Vec::new();
    let mut total = 0;
    for kind in [20, 21, 22, 35, 36, 37, 6, 7] {
        for near in [false, true] {
            total += travel(&mut data, kind, near);
        }
    }
    assert_eq!(total, 2390);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("miner-flight.bin"), data).unwrap();
    }
}
