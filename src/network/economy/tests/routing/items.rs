//! Give each building enough stock to exercise its complete distribution
//! turn. Receivers never update, and a blocked receiver keeps its place.
use super::{
    outlets::{arrange, sync_differs},
    *,
};
use crate::{
    game::content::block_stats,
    network::{
        buildings::{cargo, driver, payload_loader, sandbox::SandboxSystem, stack},
        codec::Reads,
        economy::{drilling, inventory_total, loader, separation},
        outbound::NOOP,
        world::DynamicWorld,
    },
};
use std::{collections::HashMap, path::PathBuf};

fn unload(world: &DynamicWorld, ports: [i32; 4], item: i16, tick: i32) -> u8 {
    *world.game_state.simulation_time.write() = tick as f32;
    for (i, p) in ports.iter().enumerate() {
        let mut q = world.tiles.get_mut(p).unwrap();
        if stack::is_stack(q.block) {
            continue;
        }
        let full = tick % 80 < 12 || (tick + 13 * i as i32) % 53 <= 9;
        q.stored_item = if full { 5 } else { -1 };
        q.stored_amount = i32::from(full);
    }
    let (source, start) = {
        let mut tile = world.tiles.get_mut(&CENTER).unwrap();
        let capacity = if matches!(tile.block, 259 | 409) && tick % 2 == 1 {
            1
        } else {
            block_stats(tile.block).item_capacity
        };
        match tile.block {
            259 => {
                tile.stack_link = ports[2];
                tile.stack_cooldown = 0.;
                tile.conveyor_items = vec![(item, 0.); capacity as usize];
                cargo::mirror_stack(&mut tile);
            }
            412 => tile.config = vec![5, 0, 0, item as u8],
            _ => {
                tile.inventory = vec![(item, capacity)];
                tile.stored_item = -1;
                tile.stored_amount = 0;
            }
        }
        (tile.clone(), capacity)
    };
    match source.block {
        193 | 194 => separation::step(world, source, 1., 1.),
        259 => stack::advance(world, &source, 1., 1.),
        271 => driver::update(world, source, 1., 1.),
        282 => loader::unload(world, source, 1.),
        409 => payload_loader::advance(world, &NOOP, 1., &HashMap::from([(CENTER, 1.)])),
        412 => SandboxSystem::advance(world, &source, 1., |world, pos, item, from| {
            accept_logistics_item_from(world, pos, item, from, 0)
        }),
        _ => drilling::advance(world, source, 1., 1.),
    };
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
    if q.block == 412 {
        assert_eq!(stock, 0);
    } else {
        assert_eq!(
            start - stock,
            mask.count_ones() as i32,
            "block {} step {tick}",
            q.block
        );
    }
    mask
}

#[test]
fn item_outputs_reopen_each_port_without_resetting_the_cursor() {
    let data = std::env::var_os("OXIDE_PORT_READBACK")
        .map(|dir| std::fs::read(PathBuf::from(dir).join("item-ports.bin")).unwrap());
    let mut oracle = data.as_deref();
    let mut wrong = [[0usize; 17]; 3];
    let mut sent = 0;
    let mut snapshots = 0;
    for (kind, block) in [
        193, 194, 325, 326, 327, 328, 333, 334, 335, 336, 337, 338, 259, 271, 282, 409, 412,
    ]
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
                sent += mask.count_ones();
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
    assert_eq!(snapshots, 272);
    assert_eq!(wrong, [[0; 17]; 3], "order, recipients, snapshot bodies");
    assert_eq!(sent, 15972);
}
