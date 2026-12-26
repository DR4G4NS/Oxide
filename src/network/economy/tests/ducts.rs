use super::{erekir_test_world, erekir_tile, sorter_config};
use crate::network::{
    buildings::{duct, snapshot::encode_dynamic_tile_sync},
    codec::{read_tcp_packet, Writes},
    economy::{
        accept_liquid_from, accept_logistics_item_from, inventory_remove, inventory_total,
        offset_position, simulate_erekir_ducts, simulate_liquids,
    },
    outbound::NOOP,
    wire::encode_block_snapshot,
    world::DynamicWorld,
};
use std::collections::HashMap;
const A: i32 = (16 << 16) | 16;
const B: i32 = (20 << 16) | 16;

pub(super) fn record(data: &mut Vec<u8>, world: &DynamicWorld, p: i32, tick: i32) {
    let t = world.tiles.get(&p).unwrap().clone();
    let power = HashMap::from([(p, t.power_stored)]);
    let mut body = vec![];
    encode_dynamic_tile_sync(&mut body, &t, &power, Some(world)).unwrap();
    if tick % 120 == 0 {
        let packet = encode_block_snapshot(world, &t, &power).unwrap().unwrap();
        assert_eq!(&read_tcp_packet(packet.as_slice()).unwrap()[11..], body);
        let json = serde_json::to_vec(&t).unwrap();
        let saved: crate::network::world::DynamicTile = serde_json::from_slice(&json).unwrap();
        assert!(saved.valid_building_data());
    }
    data.write_i(body.len() as i32).unwrap();
    data.extend_from_slice(&body);
}

fn put(world: &DynamicWorld, p: i32, block: i16, dir: u8) {
    let mut t = erekir_tile(p, block, dir);
    t.occupied = vec![p];
    world.tiles.insert(p, t);
}

fn ports(data: &mut Vec<u8>, block: i16, rotation: u8) {
    let world = erekir_test_world();
    put(&world, A, block, rotation);
    let out = [0, 1, 2, 3].map(|d| offset_position(A, d));
    for &p in &out {
        put(&world, p, 266, 0);
    }
    let mut count = 0;
    for tick in 1..=960i32 {
        let power = match tick % 160 {
            0..=30 => 0.,
            31..=79 => 0.5,
            _ => 1.,
        };
        let dt = [0.5, 1., 1.25, 2., 3.][(tick % 5) as usize];
        let enabled = tick % 139 >= 19;
        let boost = tick % 167 >= 122;
        let filter = matches!(block, 274 | 280) && tick % 123 >= 35;
        let dir = if block == 272 || block == 273 {
            ((tick / 13) % 4) as usize
        } else {
            usize::from((rotation + 2) % 4)
        };
        let item = if block == 280 {
            ((tick / 95) % 2) as i16
        } else {
            (tick % 2) as i16
        };
        data.write_f(dt).unwrap();
        data.write_f(power).unwrap();
        for b in [enabled, boost, filter] {
            data.write_bool(b).unwrap();
        }
        data.write_b(dir as u8).unwrap();
        data.write_s(item).unwrap();
        let mut mask = 0;
        for (i, &p) in out.iter().enumerate() {
            let open = tick % 97 > 18 && (tick + i as i32 * 13) % 68 > 16;
            if open {
                mask |= 1 << i;
            }
            let mut port = world.tiles.get_mut(&p).unwrap();
            port.stored_item = if open { -1 } else { 20 };
            port.stored_amount = i32::from(!open);
        }
        data.write_b(mask).unwrap();
        let accepted = accept_logistics_item_from(&world, A, item, Some(out[dir]), 0);
        data.write_bool(accepted).unwrap();
        {
            let mut t = world.tiles.get_mut(&A).unwrap();
            t.enabled = enabled;
            t.power_stored = power;
            if boost {
                t.modifiers.apply_boost(1.5, 2.);
            }
            t.modifiers.update(dt);
            t.config = if filter { sorter_config(1) } else { vec![0] };
        }
        simulate_erekir_ducts(&world, dt, &HashMap::from([(A, power)]));
        let mut destinations = 0;
        for (i, &p) in out.iter().enumerate() {
            let id = world.tiles.get(&p).unwrap().stored_item;
            if (0..=1).contains(&id) {
                destinations |= 1 << i;
                count += 1;
            }
        }
        data.write_b(destinations).unwrap();
        data.write_f(world.tiles.get(&A).unwrap().transport_progress)
            .unwrap();
        record(data, &world, A, tick);
    }
    assert!(
        count > 35,
        "block {block} rotation {rotation} delivered {count}"
    );
}

fn bridges(data: &mut Vec<u8>, block: i16, rotation: u8) {
    let world = erekir_test_world();
    let b = crate::network::economy::erekir_offset_by(A, rotation, 4);
    let f = offset_position(A, (rotation + 2) % 4);
    put(&world, A, block, rotation);
    put(&world, b, block, rotation);
    put(&world, f, 266, 0);
    let mut withdrawn = 0.;
    for tick in 1..=960i32 {
        let dt = [1., 1., 0.5, 1., 1.5][(tick % 5) as usize];
        let enabled = tick % 84 >= 10;
        let drain = tick % 111 >= 40;
        let boost = tick % 67 >= 44 && block == 277;
        data.write_f(dt).unwrap();
        for flag in [enabled, drain, boost] {
            data.write_bool(flag).unwrap();
        }
        {
            let mut t = world.tiles.get_mut(&A).unwrap();
            t.enabled = enabled;
            if boost {
                t.modifiers.apply_boost(1.5, 2.);
            }
            t.modifiers.update(dt);
        }
        if block == 277 {
            let id = (tick % 4) as i16;
            let take = ((tick / 3) % 4) as i16;
            if drain && inventory_remove(&mut world.tiles.get_mut(&b).unwrap().inventory, take, 1) {
                withdrawn += 1.;
            }
            let accepted = accept_logistics_item_from(&world, A, id, Some(f), 0);
            data.write_bool(accepted).unwrap();
            simulate_erekir_ducts(&world, dt, &HashMap::new());
            data.write_f(world.tiles.get(&A).unwrap().production_progress)
                .unwrap();
        } else {
            if drain {
                let mut recv = world.tiles.get_mut(&b).unwrap();
                let amount = recv.liquid_amount.min(3.75);
                recv.liquid_amount -= amount;
                withdrawn += amount;
            }
            let got = accept_liquid_from(&world, Some(f), A, 0, 6.25);
            data.write_f(got).unwrap();
            simulate_liquids(&world, &NOOP, dt, &HashMap::new());
        }
        for pos in [A, b] {
            record(data, &world, pos, tick);
        }
    }
    assert!(
        withdrawn > 60.,
        "bridge {block} rotation {rotation} delivered {withdrawn}"
    );
}

fn unloader(data: &mut Vec<u8>) {
    let world = erekir_test_world();
    let from = (14 << 16) | 16;
    let to = offset_position(A, 0);
    put(&world, A, 278, 0);
    put(&world, to, 266, 0);
    put(&world, from, 347, 0);
    {
        let mut t = world.tiles.get_mut(&from).unwrap();
        t.occupied = vec![from, from + 65536, from + 1, from + 65537];
        t.inventory = vec![(5, 160), (1, 160), (17, 160)];
    }
    for tick in 1..=960 {
        let dt = if tick % 71 == 0 { 16. } else { 1. };
        let enabled = tick % 70 >= 9;
        let open = tick % 53 >= 11;
        let filter = tick % 80 >= 50;
        data.write_f(dt).unwrap();
        for flag in [enabled, open, filter] {
            data.write_bool(flag).unwrap();
        }
        {
            let mut t = world.tiles.get_mut(&A).unwrap();
            t.enabled = enabled;
            t.config = if filter { sorter_config(5) } else { vec![0] };
        }
        {
            let mut dst = world.tiles.get_mut(&to).unwrap();
            dst.stored_amount = i32::from(!open);
            dst.stored_item = if open { -1 } else { 20 };
        }
        simulate_erekir_ducts(&world, dt, &HashMap::new());
        data.write_s(world.tiles.get(&to).unwrap().stored_item)
            .unwrap();
        data.write_i(inventory_total(&world.tiles.get(&from).unwrap().inventory))
            .unwrap();
        record(data, &world, A, tick);
    }
}

#[test]
fn all_duct_directions_track_filtered_blocked_and_powered_transfers_over_960_ticks() {
    let mut data = vec![];
    for rotation in 0..4 {
        for block in [272, 273, 274, 275, 276, 280] {
            ports(&mut data, block, rotation);
        }
        for block in [277, 298] {
            bridges(&mut data, block, rotation);
        }
    }
    unloader(&mut data);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(dir).join("ducts.bin"), data).unwrap();
    }
}

#[test]
fn directional_bridge_claims_only_its_own_direction_until_source_is_removed() {
    let world = erekir_test_world();
    let feed = offset_position(A, 1);
    let lateral = offset_position(B, 1);
    let rear = offset_position(B, 2);
    let end = offset_position(B, 0);
    for pos in [A, B, end] {
        put(&world, pos, 277, 0);
    }
    for pos in [feed, lateral, rear] {
        put(&world, pos, 272, 3);
    }
    let initial = world.tiles.get(&B).unwrap().clone();
    assert_eq!(duct::admission(&world, &initial, 0, rear), Some(2));
    simulate_erekir_ducts(&world, 1., &HashMap::new());
    let t = world.tiles.get(&B).unwrap().clone();
    assert_eq!(duct::admission(&world, &t, 0, lateral), Some(1));
    assert_eq!(duct::admission(&world, &t, 0, rear), None);
    world.tiles.remove(&A);
    simulate_erekir_ducts(&world, 1., &HashMap::new());
    let t = world.tiles.get(&B).unwrap().clone();
    assert_eq!(duct::admission(&world, &t, 0, rear), Some(2));
}
