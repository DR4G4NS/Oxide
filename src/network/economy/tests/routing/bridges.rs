//! The northern output is a two-tile building whose origin is diagonally
//! offset. It touches the receiver on the same face as the incoming link.
use super::{outputs::place, *};
use crate::network::{
    buildings::{base::set_liquid, bridge},
    codec::Reads,
    economy::{inventory_count, liquids, stored_liquid_amount},
    outbound::NOOP,
    world::DynamicWorld,
};
use std::{collections::HashMap, io::Read, path::PathBuf};

const SENDER: i32 = CENTER + 4;
const PORTS: [i32; 4] = [
    CENTER + (1 << 16),
    CENTER - (1 << 16) + 1,
    CENTER - (1 << 16),
    CENTER - 1,
];

fn step(world: &DynamicWorld, tick: i32, liquid: bool, linked: bool) -> [f32; 5] {
    *world.game_state.simulation_time.write() = tick as f32;
    let mut config = vec![1];
    config.write_i(if linked { CENTER } else { -1 }).unwrap();
    world.tiles.get_mut(&SENDER).unwrap().config = config;
    let update = |p| {
        let t = world.tiles.get(&p).unwrap().clone();
        if liquid {
            liquids::advance(world, &NOOP, t, 1., Some(1.));
        } else {
            bridge::advance(world, t, 1., 1.);
        }
    };
    update(SENDER);
    for (i, p) in PORTS.iter().enumerate() {
        let full = i != 1 && (tick % 8 == 1 || (tick + 7 * i as i32) % 19 < 4);
        let mut t = world.tiles.get_mut(p).unwrap();
        if liquid {
            let cap = crate::game::content::block_stats(t.block).liquid_capacity;
            set_liquid(&mut t, 3, if full { cap } else { 0. });
        } else {
            t.stored_item = if full { 3 } else { -1 };
            t.stored_amount = i32::from(full);
        }
    }
    {
        let mut center = world.tiles.get_mut(&CENTER).unwrap();
        if liquid {
            set_liquid(&mut center, 3, 8.);
        } else {
            center.inventory = vec![(0, 1)];
        }
    }
    update(CENTER);
    [CENTER, PORTS[0], PORTS[1], PORTS[2], PORTS[3]].map(|p| {
        let t = world.tiles.get(&p).unwrap();
        if liquid {
            stored_liquid_amount(&t, 3)
        } else if p == CENTER {
            inventory_count(&t.inventory, 0) as f32
        } else if t.stored_item == 0 {
            t.stored_amount as f32
        } else {
            0.
        }
    })
}

#[test]
fn bridge_outputs_follow_proximity_and_skip_the_incoming_face_of_large_buildings() {
    let data = std::env::var_os("OXIDE_PORT_READBACK")
        .map(|dir| std::fs::read(PathBuf::from(dir).join("bridge-ports.bin")).unwrap());
    let mut oracle = data.as_deref();
    let layouts = [[1, 0, 2, 3], [2, 3, 1, 0], [0, 3, 1, 2], [3, 2, 1, 0]];
    let mut blocked = [0; 4];
    let mut wrong = [0; 4];
    let mut wrong_order = [0; 4];
    let mut wrong_sync = [0; 4];
    let mut snapshots = 0;
    for (kind, block) in [262, 263, 293, 294].into_iter().enumerate() {
        let liquid = block >= 293;
        for (variant, layout) in layouts.iter().enumerate() {
            let ids = oracle
                .as_mut()
                .map(|r| std::array::from_fn::<_, 4, _>(|_| r.read_i().unwrap() as u32 as u64));
            let world = erekir_test_world();
            let before = (variant * 2).min(4);
            let types = if liquid {
                [289, 290, 289, 289]
            } else {
                [266, 267, 266, 266]
            };
            for i in 0..=4 {
                if i == before {
                    place(&world, CENTER, block, None);
                }
                if let Some(&j) = layout.get(i) {
                    place(&world, PORTS[j], types[j], ids.map(|h| h[j]));
                }
            }
            place(&world, SENDER, block, None);
            let center = world.tiles.get(&CENTER).unwrap().clone();
            let order = router::neighbors(&world, &center)
                .into_iter()
                .map(|(p, _)| PORTS.iter().position(|&q| p == q).unwrap() as u8)
                .collect::<Vec<_>>();
            assert_eq!(order.len(), 4);
            if let Some(r) = oracle.as_mut() {
                let mut expected = [0u8; 4];
                r.read_exact(&mut expected).unwrap();
                wrong_order[kind] += usize::from(order != expected);
            }
            for tick in 1..=480 {
                let linked = tick <= 140 || (221..=300).contains(&tick) || tick > 360;
                let amounts = step(&world, tick, liquid, linked);
                if linked {
                    blocked[kind] += usize::from(amounts[2] != 0.);
                } else if tick % 8 == 1 {
                    assert!(amounts[2] > 0., "outlet remained closed at tick {tick}");
                }
                if let Some(r) = oracle.as_mut() {
                    let expected = std::array::from_fn::<_, 5, _>(|_| r.read_f().unwrap());
                    wrong[kind] += usize::from(amounts != expected);
                }
                if tick % 120 == 0 {
                    let t = world.tiles.get(&CENTER).unwrap().clone();
                    let packet = encode_block_snapshot(&world, &t, &HashMap::from([(CENTER, 1.)]))
                        .unwrap()
                        .unwrap();
                    let decoded = read_tcp_packet(packet.as_slice()).unwrap();
                    if let Some(r) = oracle.as_mut() {
                        let mut body = vec![0; r.read_i().unwrap() as usize];
                        r.read_exact(&mut body).unwrap();
                        wrong_sync[kind] += usize::from(decoded[11..] != body);
                    }
                    snapshots += 1;
                }
            }
        }
    }
    assert!(oracle.is_none_or(|r| r.is_empty()));
    assert_eq!(snapshots, 64);
    assert_eq!(
        [blocked, wrong_order, wrong, wrong_sync],
        [[0; 4]; 4],
        "deliveries toward sender, neighbour order, inventories, sync bodies"
    );
}
