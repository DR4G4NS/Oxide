use super::{erekir_test_world, erekir_tile};
use crate::{
    game::content::{block_health, block_stats},
    network::{
        codec::Writes,
        economy::inventory_total,
        wire::transfer::{item_storage_target, withdraw_storage_items},
        world::DynamicTile,
    },
};

fn total(t: &DynamicTile) -> i32 {
    match t.block {
        257..=260 | 272 | 273 | 279 => t.stored_amount,
        _ => inventory_total(&t.inventory),
    }
}

#[test]
fn building_stack_deposits_and_withdrawals_match_all_initialized_item_filters() {
    let world = erekir_test_world();
    let key = (16 << 16) | 16;
    let mut data = Vec::new();
    let mut count = 0;
    for id in 0..447i16 {
        if !block_stats(id).has_building || matches!(id, 339..=344) {
            continue;
        }
        for rot in 0..if matches!(id, 272..=280) { 4 } else { 1 } {
            for item in 0..22i16 {
                let mut tile = erekir_tile(key, id, rot);
                tile.health = block_health(id);
                tile.occupied = vec![key];
                world.tiles.insert(key, tile);
                let target = item_storage_target(&world, key);
                data.write_s(id).unwrap();
                data.write_b(rot).unwrap();
                data.write_s(item).unwrap();
                for (material, n) in [(item, 20000), (item, -3), ((item + 1) % 22, 1), (item, 4)] {
                    let accepted = target.map_or(0, |t| {
                        if n > 0 {
                            t.deposit(&world, material, n)
                        } else {
                            withdraw_storage_items(&world, t, material, -n).unwrap_or(0)
                        }
                    });
                    let t = world.tiles.get(&key).unwrap();
                    assert!((0..=n.abs()).contains(&accepted));
                    data.write_i(accepted).unwrap();
                    data.write_i(total(&t)).unwrap();
                    data.write_i(t.ammo_units as i32).unwrap();
                }
                count += 1;
            }
        }
    }
    assert_eq!(count, (282 - 6 + 9 * 3) * 22);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(dir).join("stacks.bin"), data).unwrap();
    }
}

#[test]
fn mixed_slots_and_loaded_turrets_cannot_be_used_to_create_items() {
    let world = erekir_test_world();
    let p = (12 << 16) | 12;
    for (block, limit) in [(183, 10), (184, 30), (259, 10), (279, 10), (349, 15)] {
        world.tiles.insert(p, erekir_tile(p, block, 0));
        let target = item_storage_target(&world, p).unwrap();
        let first = if block < 200 { 4 } else { 0 };
        assert_eq!(target.deposit(&world, first, 100), limit);
        assert_eq!(target.deposit(&world, first, 1), 0);
        let second = if block < 200 { 5 } else { 1 };
        assert_eq!(
            target.deposit(&world, second, 100),
            if block < 200 { limit } else { 0 }
        );
        if block == 349 {
            assert_eq!(withdraw_storage_items(&world, target, first, 1), None);
            assert_eq!(world.tiles.get(&p).unwrap().ammo_units, 30.);
        } else {
            assert_eq!(withdraw_storage_items(&world, target, first, 3), Some(3));
            assert_eq!(target.deposit(&world, first, 10), 3);
        }
    }
}
