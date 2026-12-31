//! One container leaves a loader, crosses two mass drivers, empties
//! through the unloader and reaches a payload void. The observer takes
//! graphite from the output as it becomes available.
use super::*;
use crate::network::{
    buildings::{
        activity, block_footprint, driver, payload::Motion, payload_production::fresh_build,
        placement::after_placement,
    },
    economy::inventory_total,
    outbound::NOOP,
    world::CarriedPayload,
};
use std::collections::HashMap;

const ORDERS: [[usize; 6]; 4] = [
    [0, 1, 2, 3, 4, 5],
    [5, 4, 3, 2, 1, 0],
    [1, 3, 5, 2, 4, 0],
    [2, 0, 4, 5, 1, 3],
];

#[test]
fn containers_load_cross_both_payload_driver_sizes_and_return_empty_after_unloading() {
    let mut bytes = Vec::new();
    let mut counts = [0; 5];
    for id in [402, 403] {
        let distance = if id == 402 { 3 } else { 4 };
        let (left, right) = (8 - distance, 19 + distance);
        let positions =
            [left, 8, 19, right, right + 4, 14].map(|x| x << 16 | if x == 14 { 22 } else { 14 });
        let blocks = [408, id, id, 409, 417, 443];
        // A quarter tick supplies two instructions. Pair read and
        // drain so the unloader never writes between the two.
        let code = format!(
            "getblock building fill {left} 14
getblock building tube 8 14
getblock building drain {right} 14
sensor stock fill @graphite
sensor sent drain @graphite
setprop @graphite drain 0
sensor loaded tube @progress
op add delivered delivered sent"
        );
        for (case, order) in ORDERS.into_iter().enumerate() {
            let world = logic_test_world("container route");
            bytes.write_utf(&code).unwrap();
            for (n, j) in order.into_iter().enumerate() {
                let block = blocks[j];
                let position = positions[j];
                let occupied = block_footprint(&world, position, block).unwrap();
                for &cell in &occupied {
                    assert!(world.tile_footprint.insert(cell, position).is_none());
                }
                let config = match j {
                    1 => driver::config(position, positions[2]).unwrap(),
                    5 => config(&code, &[]),
                    _ => vec![0],
                };
                let mut t = DynamicTile {
                    position,
                    block,
                    occupied,
                    team: 1,
                    config: config.clone(),
                    generation: n as u64 + 1,
                    ..Default::default()
                };
                if j == 0 {
                    let mut cargo = fresh_build(&world, 1, 345).unwrap();
                    let CarriedPayload::Build(b) = &mut cargo else {
                        unreachable!()
                    };
                    b.tile.inventory = vec![(3, 282)];
                    t.payload = Some(Box::new(cargo));
                    t.inventory = vec![(3, 36)];
                }
                world.tiles.insert(position, t);
                after_placement(&world, position, &config);
                bytes.write_b(j as u8).unwrap();
                bytes.write_s(block).unwrap();
                bytes.write_i(position).unwrap();
            }
            let mut now = 240.;
            let mut received = 0;
            // Keep the first 540 ticks intermittent on the last two
            // lines, then let both barrels recharge without interruption.
            for step in 0..1080 {
                let dt = if case < 2 {
                    1.
                } else {
                    [1., 1.25, 1.5, 0.5, 2.][step % 5]
                };
                now += dt;
                *world.game_state.simulation_time.write() = now;
                bytes.write_f(dt).unwrap();
                let mut power = HashMap::new();
                for (i, &p) in positions[..4].iter().enumerate() {
                    let on =
                        step >= 540 || case < 2 || !(18..27).contains(&((step + i * 41) % 139));
                    let available = if step >= 540 || case < 2 {
                        1.
                    } else {
                        [1., 0.5, 0., 1., 1.][((step + i * 27) / 19) % 5]
                    };
                    {
                        let mut t = world.tiles.get_mut(&p).unwrap();
                        t.enabled = on;
                        t.power_stored = available;
                    }
                    power.insert(p, available);
                    bytes.write_bool(on).unwrap();
                    bytes.write_f(available).unwrap();
                }
                activity::simulate_active_buildings(&world, &NOOP, dt, &power);
                {
                    let state = world.logic_executors.get(&positions[5]).unwrap();
                    for name in ["stock", "loaded", "sent", "delivered"] {
                        bytes.write_f(var_num(&state, name) as f32).unwrap();
                    }
                    received = var_num(&state, "delivered") as i32;
                }
                for (i, p) in positions[..5].iter().enumerate() {
                    let t = world.tiles.get(p).unwrap();
                    let stock = match t.payload.as_deref() {
                        Some(CarriedPayload::Build(b)) => inventory_total(&b.tile.inventory),
                        _ => -1,
                    };
                    bytes.write_i(stock).unwrap();
                    bytes.write_i(inventory_total(&t.inventory)).unwrap();
                    counts[i] += i32::from(stock >= 0);
                    let m = Motion::get(&t);
                    bytes.write_f(m.x).unwrap();
                    bytes.write_f(m.y).unwrap();
                    if let Some(s) = m.launcher {
                        bytes.write_f(s.charge).unwrap();
                        bytes.write_f(s.length).unwrap();
                        bytes.write_bool(s.loaded).unwrap();
                    } else {
                        assert!(!matches!(t.block, 402 | 403));
                    }
                }
                if step == 539 {
                    assert_eq!(received, if id == 403 && case >= 2 { 0 } else { 300 });
                }
            }
            assert_eq!(received, 300);
            for &position in &positions[..5] {
                assert!(world.tiles.get(&position).unwrap().payload.is_none());
            }
        }
    }
    assert_eq!(counts, [164, 2090, 285, 871, 120]);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join("container-route.bin"),
            bytes,
        )
        .unwrap();
    }
}
