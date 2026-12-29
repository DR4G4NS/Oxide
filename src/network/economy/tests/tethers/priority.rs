//! Three Manifolds unload into the same nearly full pad. Use the real
//! frame to include group iteration, controller decisions and emitted calls.
use super::*;
use crate::network::{
    buildings::construction::block_footprint,
    economy::inventory_total,
    protocol::{TAKE_ITEMS_PACKET_ID, TRANSFER_ITEM_TO_PACKET_ID},
    simulation::frame,
    units::{spawn_unit_world, unit_fields::stack_record},
};

const HOMES: [(i32, i32); 3] = [(8, 6), (22, 25), (28, 8)];
const PAD: i32 = 15 << 16 | 15;

#[test]
fn concurrent_manifolds_take_and_deliver_in_live_group_order() {
    let mut bytes = Vec::new();
    let mut totals = [0; 3];
    for team in [1, 5] {
        for free in [1, 37, 61, 100] {
            for order in [
                [0, 1, 2],
                [0, 2, 1],
                [1, 0, 2],
                [1, 2, 0],
                [2, 0, 1],
                [2, 1, 0],
            ] {
                let world = erekir_test_world();
                let frames = Frames::default();
                world.wave_rules.write().can_game_over = false;
                *world.game_state.simulation_time.write() = 60.;
                bytes.write_b(team).unwrap();
                bytes.write_i(free).unwrap();
                let mut pad = erekir_tile(PAD, 282, 0);
                pad.team = team;
                pad.stored_item = 1;
                pad.generation = 4;
                pad.occupied = block_footprint(&world, PAD, 282).unwrap();
                if free < 100 {
                    pad.inventory = vec![(1, 100 - free)];
                }
                world.tiles.insert(PAD, pad);
                let mut ids = [0; 3];
                for i in order {
                    let (x, y) = HOMES[i];
                    let pos = x << 16 | y;
                    let mut home = erekir_tile(pos, 281, 0);
                    home.team = team;
                    home.generation = i as u64 + 1;
                    home.occupied = block_footprint(&world, pos, 281).unwrap();
                    world
                        .next_enemy_id
                        .store(7100 + i as i32, std::sync::atomic::Ordering::Relaxed);
                    let id =
                        spawn_unit_world(&world, 62, team, (x * 8) as f32, (y * 8) as f32, 90.)
                            .unwrap();
                    ids[i] = id;
                    home.stored_amount = id;
                    let amount = [32, 37, 46][i];
                    home.inventory = vec![(1, amount)];
                    assert!(tether::claim(&world, &home, id, 62));
                    world.tiles.insert(pos, home);
                    bytes.write_b(i as u8).unwrap();
                    bytes.write_i(pos).unwrap();
                    bytes.write_i(id).unwrap();
                    bytes.write_i(amount).unwrap();
                }
                for step in 0..2 {
                    *world.game_state.simulation_time.write() = 240. + step as f32;
                    if step == 1 {
                        for (i, id) in ids.iter().enumerate() {
                            let mut u = world.enemies.get_mut(id).unwrap();
                            u.x = 114. + i as f32 * 10.;
                            u.y = 124.;
                            u.velocity_x = 0.;
                            u.velocity_y = 0.;
                        }
                    }
                    frame::update(&world, &frames, 1.);
                    for id in ids {
                        let u = world.enemies.get(&id).unwrap();
                        bytes.write_i(stack_record(&u).1).unwrap();
                    }
                    let n = inventory_total(&world.tiles.get(&PAD).unwrap().inventory);
                    bytes.write_i(n).unwrap();
                    if step == 1 {
                        totals[2] += n - 100 + free;
                    }
                    let packets: Vec<_> = frames
                        .0
                        .take()
                        .into_iter()
                        .filter(|p| {
                            matches!(p[0], TAKE_ITEMS_PACKET_ID | TRANSFER_ITEM_TO_PACKET_ID)
                        })
                        .collect();
                    totals[step] += packets.len() as i32;
                    bytes.write_b(packets.len() as u8).unwrap();
                    for p in packets {
                        blob(&mut bytes, &p);
                    }
                }
            }
        }
    }
    assert_eq!(totals, [144, 88, 2388]);
    if let Some(dir) = std::env::var_os("OXIDE_CARGO_FLIGHTS") {
        std::fs::write(std::path::Path::new(&dir).join("cargo-order.bin"), bytes).unwrap();
    }
}
