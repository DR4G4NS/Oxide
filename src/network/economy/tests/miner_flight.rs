use super::*;
use crate::network::{
    codec::Writes,
    outbound::NOOP,
    simulation::{campaign, simulate_support_units, units::pilot_elevation},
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
        pilot_elevation(&world, dt);
        simulate_support_units(&world, &NOOP, dt);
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

/// Sector 13 starts its Mono units with lead already in their stacks.
/// An infinite-resource team can fill its core to the incineration limit.
#[test]
fn miner_stops_and_drops_cargo_at_the_core_stack_limit_in_both_modes() {
    let mut data = Vec::new();
    let mut counters = [0; 4];
    for burn in [false, true] {
        for at_limit in [true, false] {
            for amount in [7, 20] {
                let mut world = erekir_test_world();
                world.floors.fill(33);
                world.overlays[34 * 40 + 34] = 168;
                world.wave_rules.write().core_incinerates = burn;
                let cap = crate::network::core_inventory::core_item_capacity(&world, 1);
                assert_eq!(cap, 4000);
                let limit = if burn { i32::MAX / 2 } else { cap };
                let qty = if at_limit { limit } else { limit - 1 };
                *world.game_state.core_items.write() = vec![0; 22];
                world.game_state.core_items.write()[1] = qty;
                let id = 4000 + amount;
                let mut body = ground_unit_on_tile(id, 20, (33 << 16) | 34, 100., 1.);
                body.team = 1;
                body.x = 264.;
                body.y = 272.;
                body.rotation = 110.;
                body.items = vec![(1, amount)];
                world.enemies.insert(id, body);
                world.unit_orders.insert(id, fresh_command_order(id, 4));
                data.write_bool(burn).unwrap();
                data.write_i(qty).unwrap();
                data.write_i(amount).unwrap();
                for tick in 1..=420 {
                    *world.game_state.simulation_time.write() = tick as f32 + 1000.;
                    advance_mining_transfers(&world, 1.);
                    simulate_support_units(&world, &NOOP, 1.);
                    let u = world.enemies.get(&id).unwrap().clone();
                    let target = *world.mono_mining_targets.get(&id).unwrap();
                    let stock = world.game_state.core_items.read()[1];
                    let carried = inventory_count(&u.items, 1);
                    data.write_i(carried).unwrap();
                    data.write_i(stock).unwrap();
                    data.write_i(target.mine_tile.unwrap_or(-1)).unwrap();
                    data.write_f(u.x).unwrap();
                    data.write_f(u.y).unwrap();
                    if tick == 1 {
                        assert_eq!(target.item, Some(1));
                        counters[2 * usize::from(burn) + usize::from(at_limit)] += carried;
                    }
                }
            }
        }
    }
    assert_eq!(counters, [27, 0, 27, 0]);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("miner-limits.bin"), data).unwrap();
    }
}

/// A native map can carry an explicit mine command on a team whose
/// newly created units would use the wave provider (e.g. sector 13).
#[test]
fn wave_miner_keeps_the_saved_command_until_reset_and_advances_the_beam_once() {
    use crate::network::{
        simulation::simulate_allied_units,
        units::{self, activity::Activity, mining::active_mine_tile},
        world::UnitAuthority,
    };
    let ore = (34 << 16) | 34;
    let mut data = Vec::new();
    let mut first = Vec::new();
    for stock in [4000, 0] {
        for stance in [7, 8] {
            for inherited in [true, false] {
                let mut world = erekir_test_world();
                world.floors.fill(33);
                world.overlays[34 * 40 + 34] = 168;
                {
                    let mut rules = world.wave_rules.write();
                    rules.waves_enabled = true;
                    rules.default_team = 2;
                    rules.wave_team = 1;
                    rules.core_incinerates = false;
                }
                *world.game_state.core_items.write() = vec![0; 22];
                world.game_state.core_items.write()[1] = stock;
                let id = 5150;
                let mut body = ground_unit_on_tile(id, 20, (33 << 16) | 34, 100., 1.);
                body.team = 1;
                body.x = 264.;
                body.y = 272.;
                body.rotation = 110.;
                body.items = vec![(1, 7)];
                body.restored_activity = Activity::cold(false, inherited.then_some(ore));
                body.authority = units::default_unit_authority(&world, &body);
                assert_eq!(body.authority, UnitAuthority::DefaultAi);
                world.enemies.insert(id, body.clone());
                data.write_i(stock).unwrap();
                data.write_bool(inherited).unwrap();

                let mut order = fresh_command_order(id, 4);
                order.stances = 1 << stance;
                body.authority = UnitAuthority::Command;
                body.stored_order = Some(Box::new(order));
                let start = data.len();
                units::write_unit_controller_sync(&mut data, Some(&world), &body).unwrap();
                let mut cursor = std::io::Cursor::new(&data[start..]);
                let state = units::read_unit_controller(&mut cursor, id).unwrap();
                assert_eq!(state.tag, 9);
                assert_eq!(cursor.position() as usize, data.len() - start);
                units::apply_controller_snapshot(&world, id, state);
                units::finalize_controller_after_load(&world, id);
                for tick in 1..=420 {
                    *world.game_state.simulation_time.write() = tick as f32;
                    advance_mining_transfers(&world, 1.);
                    let prior = world.enemies.get(&id).unwrap().clone();
                    units::activity::advance(&world, &prior, 1.);
                    simulate_allied_units(&world, &NOOP, 1.);
                    let unit = world.enemies.get(&id).unwrap().clone();
                    assert_eq!(unit.authority, UnitAuthority::Command);
                    let tile = active_mine_tile(&world, &unit, None);
                    let carried = inventory_count(&unit.items, 1);
                    if tick == 1 {
                        first.push((carried, tile.is_some(), unit.mine_progress));
                    }
                    data.write_i(carried).unwrap();
                    data.write_i(world.game_state.core_items.read()[1]).unwrap();
                    data.write_i(tile.unwrap_or(-1)).unwrap();
                    for v in [
                        unit.mine_progress,
                        unit.x,
                        unit.y,
                        unit.rotation,
                        unit.velocity_x,
                        unit.velocity_y,
                    ] {
                        data.write_f(v).unwrap();
                    }
                }
                units::reset_unit_authority(&world, id);
                let reset = world.enemies.get(&id).unwrap().clone();
                assert_eq!(reset.authority, UnitAuthority::DefaultAi);
                assert!(!units::unit_uses_command_ai(Some(&world), &reset));
                units::write_unit_controller_sync(&mut data, Some(&world), &reset).unwrap();
            }
        }
    }
    assert_eq!(
        first,
        [
            (0, false, 2.5),
            (0, false, 0.),
            (7, true, 2.5),
            (7, false, 0.),
            (7, true, 2.5),
            (7, false, 0.),
            (7, true, 2.5),
            (7, false, 0.)
        ]
    );
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join("miner-controller.bin"),
            data,
        )
        .unwrap();
    }
}
