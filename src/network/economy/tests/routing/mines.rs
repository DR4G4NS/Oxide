//! Drills and separators share a rotational cursor over the current
//! proximity. No ore needs to be produced for stored items to leave.
use super::{
    outlets::{arrange, sync_differs},
    *,
};
use crate::{
    game::content::block_stats,
    network::{
        codec::Reads,
        economy::{drilling, inventory_total, separation},
        world::DynamicWorld,
    },
};
use std::path::PathBuf;

fn unload(world: &DynamicWorld, ports: [i32; 4], item: i16, tick: i32) -> u8 {
    *world.game_state.simulation_time.write() = tick as f32;
    for (i, p) in ports.iter().enumerate() {
        let mut q = world.tiles.get_mut(p).unwrap();
        let full = tick % 80 < 12 || (tick + 13 * i as i32) % 53 <= 9;
        q.stored_item = if full { 5 } else { -1 };
        q.stored_amount = i32::from(full);
    }
    let mut source = world.tiles.get(&CENTER).unwrap().clone();
    let capacity = block_stats(source.block).item_capacity;
    source.inventory = vec![(item, capacity)];
    source.stored_item = -1;
    source.stored_amount = 0;
    if drilling::handles(source.block) {
        drilling::advance(world, source, 1., 1.);
    } else {
        separation::step(world, source, 1., 1.);
    }
    let mut mask = 0u8;
    for (i, p) in ports.iter().enumerate() {
        let q = world.tiles.get(p).unwrap();
        if q.stored_item == item {
            assert_eq!(q.stored_amount, 1);
            mask |= 1 << i;
        }
    }
    let q = world.tiles.get(&CENTER).unwrap();
    let stock = inventory_total(&q.inventory) + q.stored_amount;
    assert_eq!(capacity - stock, mask.count_ones() as i32);
    mask
}

#[test]
fn mine_and_separator_outputs_reopen_each_port_without_resetting_the_cursor() {
    let data = std::env::var_os("OXIDE_PORT_READBACK")
        .map(|dir| std::fs::read(PathBuf::from(dir).join("mine-ports.bin")).unwrap());
    let mut oracle = data.as_deref();
    let mut wrong = [[0usize; 12]; 3];
    let mut sent = 0;
    let mut snapshots = 0;
    for (kind, block) in [193, 194, 325, 326, 327, 328, 333, 334, 335, 336, 337, 338]
        .into_iter()
        .enumerate()
    {
        let item = if matches!(block, 333 | 334) {
            crate::game::drilling::drill(block).unwrap().output
        } else {
            0
        };
        for variant in 0..PORT_LAYOUTS.len() {
            let mut world = erekir_test_world();
            world.floors.fill(33);
            world.overlays.fill(167);
            let (ports, different) = arrange(&world, block, 266, item, variant, &mut oracle);
            wrong[0][kind] += usize::from(different);
            for tick in 1..=480 {
                let mask = unload(&world, ports, item, tick);
                if mask != 0 {
                    sent += 1;
                }
                if let Some(r) = oracle.as_mut() {
                    wrong[1][kind] += usize::from(mask != r.read_b().unwrap());
                }
                if tick % 120 == 0 {
                    wrong[2][kind] += usize::from(sync_differs(&world, &mut oracle));
                    snapshots += 1;
                }
            }
        }
    }
    assert!(oracle.is_none_or(|r| r.is_empty()));
    assert_eq!(snapshots, 192);
    assert_eq!(wrong, [[0; 12]; 3], "order, recipients, snapshot bodies");
    assert_eq!(sent, 3744);
}
