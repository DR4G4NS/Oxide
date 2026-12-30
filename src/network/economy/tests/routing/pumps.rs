//! Full pumps have zero production on the test step. A different outlet
//! order still changes the pressure seen by the next neighbour.
use super::{outputs::place, *};
use crate::{
    game::content::block_stats,
    network::{
        buildings::base::set_liquid,
        codec::Reads,
        economy::{liquids, stored_liquid_amount},
        outbound::NOOP,
        world::DynamicWorld,
    },
};
use std::{collections::HashMap, io::Read, path::PathBuf};

fn outputs(id: i16) -> [i32; 4] {
    let size = i32::from(block_stats(id).size);
    let low = (size - 1) / 2 + 1;
    let high = size / 2 + 1;
    [
        CENTER + (high << 16),
        CENTER + high,
        CENTER - (low << 16),
        CENTER - low,
    ]
}

fn step(world: &DynamicWorld, ports: [i32; 4], fluid: i16, tick: i32) -> [f32; 5] {
    *world.game_state.simulation_time.write() = tick as f32;
    let mut expected = 0.;
    for (i, p) in ports.iter().enumerate() {
        let fraction = if tick % 64 < 8 {
            1.
        } else {
            ((tick + i as i32 * 7) % 17) as f32 / 16.
        };
        let mut peer = world.tiles.get_mut(p).unwrap();
        let amount = fraction * block_stats(peer.block).liquid_capacity;
        set_liquid(&mut peer, fluid, amount);
        expected += amount;
    }
    let source = {
        let mut t = world.tiles.get_mut(&CENTER).unwrap();
        let cap = block_stats(t.block).liquid_capacity;
        set_liquid(&mut t, fluid, cap);
        expected += cap;
        t.clone()
    };
    liquids::advance(world, &NOOP, source, 1., Some(1.));
    let stock = [CENTER, ports[0], ports[1], ports[2], ports[3]]
        .map(|p| stored_liquid_amount(&world.tiles.get(&p).unwrap(), fluid));
    assert!((stock.iter().sum::<f32>() - expected).abs() < 0.0001);
    stock
}

#[test]
fn pump_output_pressure_tracks_the_filling_order_and_reopening_of_all_four_ports() {
    let data = std::env::var_os("OXIDE_PORT_READBACK")
        .map(|dir| std::fs::read(PathBuf::from(dir).join("pump-ports.bin")).unwrap());
    let mut oracle = data.as_deref();
    let mut snapshots = 0;
    let mut wrong = [[0usize; 6]; 3];
    for (kind, block) in [283, 284, 285, 295, 329, 331].into_iter().enumerate() {
        let ports = outputs(block);
        let fluid = block_stats(block).pump_liquid.max(0);
        for (variant, layout) in PORT_LAYOUTS.iter().enumerate() {
            let ids = oracle.as_mut().map(|r| {
                assert_eq!(r.read_s().unwrap(), fluid);
                std::array::from_fn::<_, 4, _>(|_| r.read_i().unwrap() as u32 as u64)
            });
            let mut world = erekir_test_world();
            world.floors.fill(if block >= 329 { 33 } else { 21 });
            let before = (variant * 2).min(4);
            for i in 0..=4 {
                if i == before {
                    place(&world, CENTER, block, None);
                }
                if let Some(&j) = layout.get(i) {
                    place(&world, ports[j], 289, ids.map(|h| h[j]));
                }
            }
            let center = world.tiles.get(&CENTER).unwrap().clone();
            let order = router::neighbors(&world, &center)
                .into_iter()
                .map(|(p, _)| ports.iter().position(|&q| p == q).unwrap() as u8)
                .collect::<Vec<_>>();
            assert_eq!(order.len(), 4);
            if let Some(r) = oracle.as_mut() {
                let mut expected = [0u8; 4];
                r.read_exact(&mut expected).unwrap();
                wrong[0][kind] += usize::from(order != expected);
            } else {
                assert_eq!(
                    &order[before..],
                    &layout[before..]
                        .iter()
                        .map(|&p| p as u8)
                        .collect::<Vec<_>>()
                );
            }
            for tick in 1..=480 {
                let stock = step(&world, ports, fluid, tick);
                if let Some(r) = oracle.as_mut() {
                    let expected = std::array::from_fn::<_, 5, _>(|_| r.read_f().unwrap());
                    wrong[1][kind] += usize::from(stock != expected);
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
                        wrong[2][kind] += usize::from(decoded[11..] != body);
                    }
                    snapshots += 1;
                }
            }
        }
    }
    assert!(oracle.is_none_or(|r| r.is_empty()));
    assert_eq!(snapshots, 96);
    assert_eq!(wrong, [[0; 6]; 3], "order, liquid amounts, snapshot bodies");
}
