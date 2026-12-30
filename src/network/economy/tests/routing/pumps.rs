//! Full pumps have zero production on the test step. A different outlet
//! order still changes the pressure seen by the next neighbour.
use super::{
    outlets::{arrange, sync_differs},
    *,
};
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
use std::path::PathBuf;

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
        let fluid = block_stats(block).pump_liquid.max(0);
        for variant in 0..PORT_LAYOUTS.len() {
            let mut world = erekir_test_world();
            world.floors.fill(if block >= 329 { 33 } else { 21 });
            let (ports, different) = arrange(&world, block, 289, fluid, variant, &mut oracle);
            wrong[0][kind] += usize::from(different);
            for tick in 1..=480 {
                let stock = step(&world, ports, fluid, tick);
                if let Some(r) = oracle.as_mut() {
                    let expected = std::array::from_fn::<_, 5, _>(|_| r.read_f().unwrap());
                    wrong[1][kind] += usize::from(stock != expected);
                }
                if tick % 120 == 0 {
                    wrong[2][kind] += usize::from(sync_differs(&world, &mut oracle));
                    snapshots += 1;
                }
            }
        }
    }
    assert!(oracle.is_none_or(|r| r.is_empty()));
    assert_eq!(snapshots, 96);
    assert_eq!(wrong, [[0; 6]; 3], "order, liquid amounts, snapshot bodies");
}
