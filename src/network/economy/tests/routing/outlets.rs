//! Four independent receivers. Depending on the layout, zero, two
//! or four of them exist before their source is placed.
use super::{outputs::place, *};
use crate::{
    game::content::block_stats,
    network::{codec::Reads, world::DynamicWorld},
};
use std::{collections::HashMap, io::Read};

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

pub(super) fn arrange(
    world: &DynamicWorld,
    block: i16,
    receiver: i16,
    resource: i16,
    variant: usize,
    oracle: &mut Option<&[u8]>,
) -> ([i32; 4], bool) {
    let ports = outputs(block);
    let layout = &PORT_LAYOUTS[variant];
    let ids = oracle.as_mut().map(|r| {
        assert_eq!(r.read_s().unwrap(), resource);
        std::array::from_fn::<_, 4, _>(|_| r.read_i().unwrap() as u32 as u64)
    });
    let before = (variant * 2).min(4);
    for i in 0..=4 {
        if i == before {
            place(world, CENTER, block, None);
        }
        if let Some(&j) = layout.get(i) {
            // A stack terminal needs an inbound segment behind it.
            let peer = if block == 259 && j == 2 {
                block
            } else {
                receiver
            };
            place(world, ports[j], peer, ids.map(|h| h[j]));
        }
    }
    let center = world.tiles.get(&CENTER).unwrap().clone();
    let order = router::neighbors(world, &center)
        .into_iter()
        .map(|(p, _)| ports.iter().position(|&q| p == q).unwrap() as u8)
        .collect::<Vec<_>>();
    assert_eq!(order.len(), 4);
    if let Some(r) = oracle.as_mut() {
        let mut expected = [0u8; 4];
        r.read_exact(&mut expected).unwrap();
        return (ports, order != expected);
    }
    assert_eq!(
        &order[before..],
        &layout[before..]
            .iter()
            .map(|&p| p as u8)
            .collect::<Vec<_>>()
    );

    (ports, false)
}

pub(super) fn sync_differs(world: &DynamicWorld, oracle: &mut Option<&[u8]>) -> bool {
    let t = world.tiles.get(&CENTER).unwrap().clone();
    let packet = encode_block_snapshot(world, &t, &HashMap::from([(CENTER, 1.)]))
        .unwrap()
        .unwrap();
    let decoded = read_tcp_packet(packet.as_slice()).unwrap();
    if let Some(r) = oracle.as_mut() {
        let mut body = vec![0; r.read_i().unwrap() as usize];
        r.read_exact(&mut body).unwrap();
        return decoded[11..] != body;
    }
    false
}
