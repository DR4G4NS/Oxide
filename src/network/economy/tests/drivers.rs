use super::{ducts::record, erekir_test_world, erekir_tile};
use crate::network::{
    buildings::{
        block_footprint,
        driver::{config, Driver},
    },
    codec::Writes,
    economy::{inventory_add, inventory_total},
    simulation::simulate_mass_drivers,
};
use std::collections::HashMap;

const A: i32 = (10 << 16) | 10;
const B: i32 = (24 << 16) | 24;
const C: i32 = (8 << 16) | 24;
const D: i32 = (20 << 16) | 10;
const OUT: i32 = (22 << 16) | 10;

fn run(data: &mut Vec<u8>, case: i32) {
    let world = erekir_test_world();
    let order: &[i32] = match case {
        0 => &[A, D],
        1 => &[A, B, C, D],
        _ => &[D, C, B, A],
    };
    data.write_b(order.len() as u8).unwrap();
    for (i, &p) in order.iter().chain([&OUT]).enumerate() {
        let id = if p == OUT { 266 } else { 271 };
        let mut t = erekir_tile(p, id, 0);
        t.generation = (i + 1) as u64;
        t.occupied = block_footprint(&world, p, id).unwrap();
        world.tiles.insert(p, t);
        data.write_i(p).unwrap();
    }
    let mut given = 0;
    let mut received = 0;
    for tick in 1..=1440i32 {
        let dt = if case == 2 {
            [0.5, 1., 1.25, 1.5, 2.][(tick % 5) as usize]
        } else {
            1.
        };
        let blocked = tick % 196 >= 135;
        data.write_f(dt).unwrap();
        data.write_bool(blocked).unwrap();
        {
            let mut out = world.tiles.get_mut(&OUT).unwrap();
            out.stored_item = if blocked { 20 } else { -1 };
            out.stored_amount = i32::from(blocked);
        }
        let mut power = HashMap::new();
        for (i, &p) in order.iter().enumerate() {
            let phase = tick + i as i32 * 37;
            let link = if p == D || (case == 2 && phase % 289 < 42) {
                -1
            } else if case == 2 && p == C && tick % 313 >= 200 {
                A
            } else {
                D
            };
            let supply = if case == 0 {
                1.
            } else {
                match phase % 221 {
                    0..=33 => 0.,
                    34..=80 => 0.5,
                    _ => 1.,
                }
            };
            let on = case == 0 || phase % 253 > 22;
            let boost = case == 2 && phase % 177 >= 109;
            let mut t = world.tiles.get_mut(&p).unwrap();
            t.enabled = on;
            t.power_stored = supply;
            power.insert(p, supply);
            if boost {
                t.modifiers.apply_boost(1.5, 2.);
            }
            t.modifiers.update(dt);
            t.config = config(p, link).unwrap();
            let id = (phase % 9) as i16;
            let n = if p == D {
                0
            } else if tick == 1 {
                12
            } else if phase % 77 == 0 {
                (120 - inventory_total(&t.inventory)).clamp(0, 19)
            } else {
                0
            };
            inventory_add(&mut t.inventory, id, n);
            given += n;
            data.write_i(link).unwrap();
            data.write_f(supply).unwrap();
            data.write_bool(on).unwrap();
            data.write_bool(boost).unwrap();
            data.write_s(id).unwrap();
            data.write_i(n).unwrap();
        }
        simulate_mass_drivers(&world, dt, &power);
        crate::network::combat::simulate_projectiles(&world, &crate::network::outbound::NOOP, dt);
        let item = world.tiles.get(&OUT).unwrap().stored_item;
        data.write_s(item).unwrap();
        if (0..20).contains(&item) {
            received += 1;
        }
        let mut stock = world
            .projectiles
            .iter()
            .filter_map(|p| match p.motion?.data {
                crate::network::world::BulletData::Driver(load) => Some(load.total()),
                _ => None,
            })
            .sum::<i32>();
        for &p in order {
            let t = world.tiles.get(&p).unwrap().clone();
            let d = Driver::of(&t);
            assert!(d.valid(271));
            data.write_f(d.reload).unwrap();
            data.write_b(t.mass_driver_waiting.len() as u8).unwrap();
            for &w in &t.mass_driver_waiting {
                data.write_i(w).unwrap();
            }
            stock += inventory_total(&t.inventory)
                + t.mass_driver_incoming.iter().map(|q| q.2).sum::<i32>();
            record(data, &world, p, tick);
            if tick % 137 == 0 {
                let json = serde_json::to_vec(&t).unwrap();
                world
                    .tiles
                    .insert(p, serde_json::from_slice(&json).unwrap());
            }
        }
        // In the third trace two bolts converge on a blocked receiver.
        // The JAR retains at most twice its nominal capacity, losing the
        // last four items when the second bolt lands.
        let lost = if case == 2 && tick >= 1094 { 4 } else { 0 };
        if case == 2 && tick == 1094 {
            assert_eq!(
                inventory_total(&world.tiles.get(&D).unwrap().inventory),
                240
            );
        }
        data.write_i(lost).unwrap();
        assert_eq!(received + stock + lost, given, "case {case} tick {tick}");
    }
    assert!(received > 50, "case {case} delivered {received}");
}

#[test]
fn mass_driver_queues_aim_reload_and_release_across_mixed_shots_and_blocked_receivers() {
    let mut data = vec![];
    for case in 0..3 {
        run(&mut data, case);
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(dir).join("drivers.bin"), data).unwrap();
    }
}
