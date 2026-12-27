use super::{ducts::record, erekir_test_world, erekir_tile};
use crate::network::{
    buildings::stack,
    codec::Writes,
    economy::{accept_logistics_item_from, offset_position, simulate_erekir_ducts},
    wire::transfer::item_storage_target,
    world::DynamicWorld,
};
use std::collections::HashMap;

const A: i32 = (16 << 16) | 16;

fn put(world: &DynamicWorld, p: i32, id: i16, r: u8, generation: u64) {
    let mut t = erekir_tile(p, id, r);
    t.occupied = vec![p];
    t.generation = generation;
    world.tiles.insert(p, t);
}

fn shapes(data: &mut Vec<u8>) {
    let world = erekir_test_world();
    for id in [259, 279] {
        for other in [259, 279] {
            for mut code in 0..625 {
                for d in 0..4 {
                    let p = offset_position(A, d);
                    let rot = (code % 5) as u8;
                    if rot == 0 {
                        world.tiles.remove(&p);
                    } else {
                        put(&world, p, other, rot - 1, d as u64 + 2);
                    }
                    code /= 5;
                }
                let center = erekir_tile(A, id, 0);
                data.write_b(stack::state(&world, &center)).unwrap();
            }
        }
    }
}

fn line(data: &mut Vec<u8>, id: i16, r: u8, kind: u8) {
    let world = erekir_test_world();
    let end = if kind == 1 { (r + 1) % 4 } else { r };
    let mut order = vec![A];
    put(&world, A, id, r, 1);
    for index in 1..[3, 4, 3, 1][kind as usize] {
        let p = offset_position(*order.last().unwrap(), if index == 1 { r } else { end });
        order.push(p);
        let next = if kind == 2 && index == 1 {
            538 - id
        } else {
            id
        };
        put(&world, p, next, end, index as u64 + 1);
    }
    let last = *order.last().unwrap();
    let source = offset_position(A, (r + 2) % 4);
    put(&world, source, 266, 0, 6);
    let out = [end, (end + 1) % 4, (end + 3) % 4].map(|d| offset_position(last, d));
    for (i, &p) in out.iter().enumerate() {
        put(&world, p, 266, 0, 7 + i as u64);
    }
    let mut sent = 0;
    for tick in 1..=960i32 {
        let dt = [1., 0.5, 1.25, 2., 3.][(tick % 5) as usize];
        let power = match tick % 180 {
            0..=30 => 0.,
            31..=89 => 0.5,
            _ => 1.,
        };
        let item = ((tick / 90) % 2) as i16;
        let mut mask = 0u8;
        for (i, &p) in out.iter().enumerate() {
            let open = tick % 137 > 49 && (tick + 17 * i as i32) % 62 > 10;
            if open {
                mask |= 1 << i;
            }
            let mut t = world.tiles.get_mut(&p).unwrap();
            t.stored_amount = i32::from(!open);
            t.stored_item = if open { -1 } else { 20 };
        }
        let n = if tick % 61 == 0 || kind == 3 { 3 } else { 0 };
        let accepted = if n > 0 {
            item_storage_target(&world, A)
                .unwrap()
                .deposit(&world, item, n)
        } else {
            i32::from(accept_logistics_item_from(&world, A, item, Some(source), 0))
        };
        data.write_f(dt).unwrap();
        data.write_f(power).unwrap();
        data.write_s(item).unwrap();
        for b in [mask, n as u8, accepted as u8] {
            data.write_b(b).unwrap();
        }
        let mut grid = HashMap::new();
        for (i, &p) in order.iter().enumerate() {
            let on = (tick + 37 * i as i32) % 173 >= 24;
            let speed = (tick + 7 * i as i32) % 109 > 76;
            data.write_bool(on).unwrap();
            data.write_bool(speed).unwrap();
            let mut t = world.tiles.get_mut(&p).unwrap();
            t.enabled = on;
            if t.block == 279 {
                grid.insert(p, power);
                t.power_stored = power;
            }
            if speed {
                t.modifiers.apply_boost(1.5, 2.);
            }
            t.modifiers.update(dt);
        }
        simulate_erekir_ducts(&world, dt, &grid);
        for &p in &out {
            let item = world.tiles.get(&p).unwrap().stored_item;
            if (0..2).contains(&item) {
                sent += 1;
            }
            data.write_s(item).unwrap();
        }
        for &p in &order {
            data.write_b(world.tiles.get(&p).unwrap().stack_state)
                .unwrap();
            record(data, &world, p, tick);
        }
    }
    if kind != 3 || id == 279 {
        assert!(sent > 50, "{id} rotation {r} kind {kind} sent {sent}");
    } else {
        assert_eq!(sent, 0);
    }
}

#[test]
fn stack_lines_derive_roles_and_reel_packages_across_rotations_and_power_changes() {
    let mut data = Vec::new();
    shapes(&mut data);
    assert_eq!(data.len(), 2500);
    for id in [259, 279] {
        for r in 0..4 {
            for kind in 0..4 {
                line(&mut data, id, r, kind);
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(dir).join("stack-lines.bin"), data).unwrap();
    }
}
