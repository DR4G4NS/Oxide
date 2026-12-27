use super::{erekir_test_world, erekir_tile};
use crate::{
    compat_target::SimulationVersion,
    engine::save_io::{apply_msav_building_tail_revision, write_msav_building_chunk_for_version},
    network::{
        buildings::{
            conveyor::{deposit_on_belt, withdraw, Belt},
            snapshot::encode_dynamic_tile_sync,
        },
        codec::{read_tcp_packet, Writes},
        economy::{accept_plain_conveyor_item, simulate_logistics, update_transport},
        wire::encode_block_snapshot,
        world::DynamicTile,
    },
};
use std::collections::HashMap;

#[test]
fn conveyor_legacy_offsets_and_invalid_lengths_are_bounded() {
    let mut tile = erekir_tile(0, 257, 0);
    let bytes = [0, 0, 0, 2, 2, 129, 128, 9, 1, 127, 127, 3];
    apply_msav_building_tail_revision(&mut tile, &bytes, 0).unwrap();
    assert_eq!(tile.conveyor_items, [(1, 1.), (2, 0.)]);
    let b = Belt::live(&tile).unwrap();
    assert_eq!((b.offset(0), b.offset(1)), (1., -1.));
    assert_eq!(b.minimum, 0.);
    for raw in [
        &[0, 0, 0, 4][..],
        &[255, 255, 255, 255],
        &bytes[..9],
        &[0, 0, 0, 1, 0, 99, 0, 0],
        &[0, 0, 0, 0, 0],
    ] {
        assert!(apply_msav_building_tail_revision(&mut tile, raw, 1).is_err());
        assert_eq!(tile.conveyor_items, [(1, 1.), (2, 0.)]);
    }
}

#[test]
fn live_belt_queues_keep_lateral_positions_and_order_over_960_ticks() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut bytes = vec![];
        for order in 0..3 {
            for block in [257, 258, 260] {
                trace(&mut bytes, version, block, order);
            }
        }
        jam(&mut bytes, version);
        if let Some(path) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
            std::fs::write(
                std::path::PathBuf::from(path).join(format!("belts-{}.bin", version.name())),
                bytes,
            )
            .unwrap();
        }
    }
}

fn trace(data: &mut Vec<u8>, version: SimulationVersion, block: i16, order: u8) {
    let mut world = erekir_test_world();
    world.game_state.simulation_version = version;
    let power = HashMap::new();
    let a = (48 << 16) | 48;
    let b = a + (1 << 16);
    let sources = [a - 1, a + 1, a - (1 << 16)];
    let sites = [a, b, sources[0], sources[1], sources[2]];
    let generations = if order == 1 { [1, 2, 3, 4, 5] } else { [0; 5] };
    for (pos, generation) in sites.into_iter().zip(generations) {
        let mut t = erekir_tile(pos, block, 0);
        t.generation = generation;
        world.tiles.insert(pos, t);
    }
    data.write_s(block).unwrap();
    let mut total = 0;
    let mut withdrawn = 0;
    let mut lateral = 0;
    for tick in 1..=960 {
        let mut taken = 0;
        for item in 0..3 {
            if tick % 7 == 0 && !(201..=275).contains(&tick) {
                taken += withdraw(&mut world.tiles.get_mut(&b).unwrap(), item, 1);
            }
        }
        withdrawn += taken;
        data.write_i(taken).unwrap();
        let item = (tick / 11 % 3) as i16;
        let amount = if tick % 89 == 1 {
            deposit_on_belt(&mut world.tiles.get_mut(&a).unwrap(), item, 4)
        } else if tick % 11 == 0 {
            i32::from(accept_plain_conveyor_item(
                &world,
                a,
                item,
                Some(sources[tick / 11 % 3]),
            ))
        } else {
            0
        };
        data.write_i(amount).unwrap();
        total += amount;
        {
            let mut src = world.tiles.get_mut(&a).unwrap();
            src.enabled = !(90..=105).contains(&tick);
            if (369..=520).contains(&tick) {
                src.modifiers.apply_boost(1.5, 2.);
            }
            src.modifiers.update(1.);
        }
        if order == 0 {
            // Keep the isolated input/output trace in its original fixed order.
            for pos in [a, b] {
                let tile = world.tiles.get(&pos).unwrap().clone();
                update_transport(&world, tile, 1., 0.);
            }
        } else {
            // Exercise the complete group in placement and map load order.
            simulate_logistics(&world, 1., &power);
            let group = world.game_state.extras.buildings.lock();
            for (pos, generation) in sites.into_iter().zip(generations) {
                let slot = group.slot(pos, generation).map_or(-1, |i| i as i32);
                data.write_i(slot).unwrap();
            }
        }
        let mut active = 0;
        for position in [a, b] {
            let t = world.tiles.get(&position).unwrap().clone();
            let belt = Belt::of(&t, &t.conveyor_items);
            active += t.stored_amount;
            data.write_b(t.conveyor_items.len() as u8).unwrap();
            data.write_f(belt.minimum).unwrap();
            for (i, &(item, y)) in t.conveyor_items.iter().enumerate().rev() {
                data.write_s(item).unwrap();
                data.write_f(belt.offset(i)).unwrap();
                data.write_f(y).unwrap();
                lateral += usize::from(belt.offset(i) != 0.);
            }
            if tick == 1 || tick % 40 == 0 || tick == 97 {
                let mut body = Vec::new();
                encode_dynamic_tile_sync(&mut body, &t, &power, Some(&world)).unwrap();
                let packet = encode_block_snapshot(&world, &t, &power).unwrap().unwrap();
                let unframed = read_tcp_packet(packet.as_slice()).unwrap();
                assert_eq!(&unframed[11..], body);
                let chunk = write_msav_building_chunk_for_version(&t, 13).unwrap();
                assert_eq!(&chunk[5..], body);
                let parsed: DynamicTile =
                    serde_json::from_slice(&serde_json::to_vec(&t).unwrap()).unwrap();
                assert_eq!(parsed.conveyor_items, t.conveyor_items);
                let mut saved = erekir_tile(position, block, 0);
                let start = body.len() - 4 - 4 * t.conveyor_items.len();
                apply_msav_building_tail_revision(&mut saved, &body[start..], 1).unwrap();
                assert_eq!(saved.stored_amount, t.stored_amount);
                data.write_i(body.len() as i32).unwrap();
                data.extend_from_slice(&body);
            }
        }
        assert_eq!(total, active + withdrawn, "tick {tick}, block {block}");
    }
    assert!(
        lateral > 30 && withdrawn > 20,
        "{block}: lateral {lateral}, withdrawn {withdrawn}"
    );
}

/// The historical runaway-progress bug produced unreachable offsets. Repair
/// the queue once and give the independent client both recovered belts.
fn jam(data: &mut Vec<u8>, version: SimulationVersion) {
    let mut world = erekir_test_world();
    world.game_state.simulation_version = version;
    let power = HashMap::new();
    let a = (48 << 16) | 48;
    let b = a + (1 << 16);
    for (key, items) in [
        (a, vec![(5, 17725.977), (6, 17725.879), (7, 17725.7)]),
        (b, vec![(8, 1.), (9, 0.6), (10, 0.2)]),
    ] {
        let mut t = erekir_tile(key, 257, 0);
        t.conveyor_items = items;
        world.tiles.insert(key, t);
    }
    for tick in 0..=720 {
        simulate_logistics(&world, 1., &power);
        for pos in [b, a] {
            let t = world.tiles.get(&pos).unwrap().clone();
            super::assert_valid_plain_conveyor_queue(&t.conveyor_items);
            if tick % 360 == 0 {
                let frame = encode_block_snapshot(&world, &t, &power).unwrap().unwrap();
                let packet = read_tcp_packet(frame.as_slice()).unwrap();
                data.write_i((packet.len() - 11) as i32).unwrap();
                data.extend_from_slice(&packet[11..]);
            }
        }
    }
}
