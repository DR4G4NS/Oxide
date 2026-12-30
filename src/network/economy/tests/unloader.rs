mod returning;

use super::{ducts::record, erekir_test_world, erekir_tile, sorter_config};
use crate::network::{
    buildings::block_footprint,
    codec::Writes,
    economy::{inventory_count, simulate_erekir_ducts, simulate_unloaders},
    world::{register_team_core, DynamicWorld, TeamCore},
};

const A: i32 = (16 << 16) | 16;
const W: i32 = (14 << 16) | 16;
const E: i32 = (17 << 16) | 16;
const N: i32 = A + 1;
const S: i32 = A - 1;
const MATERIALS: [i16; 3] = [0, 1, 5];

fn put(world: &DynamicWorld, p: i32, block: i16, generation: u64) {
    let mut t = erekir_tile(p, block, 0);
    t.generation = generation;
    t.occupied = block_footprint(world, p, block).unwrap();
    if block == 339 {
        register_team_core(
            world,
            1,
            TeamCore {
                position: p,
                block,
                health: 100.,
                max_health: 100.,
            },
        );
    }
    world.tiles.insert(p, t);
}

fn run(data: &mut Vec<u8>, kind: i32) {
    let world = erekir_test_world();
    let direct = matches!(kind, 3 | 4);
    let linked = kind == 5;
    if kind >= 4 {
        crate::network::simulation::campaign::test_base(&world, "serpulo-170");
    }
    put(&world, A, 270, 1);
    let pair = match kind {
        0 => [345, 345],
        1 => [181, 181],
        2 | 5 => [345, 181],
        _ => [345, 339],
    };
    let east = if direct { E + (1 << 16) } else { E };
    let neighbors = [W, east];
    if linked {
        put(&world, (12 << 16) | 16, 339, 6);
    }
    for (i, (&p, &b)) in neighbors.iter().zip(pair.iter()).enumerate() {
        put(&world, p, b, i as u64 + 2);
        let mut t = world.tiles.get_mut(&p).unwrap();
        for item in MATERIALS {
            let n = if b == 181 {
                if item == 5 && i == 0 {
                    10
                } else {
                    0
                }
            } else {
                200
            };
            data.write_i(n).unwrap();
            if b == 339 || (linked && p == W) {
                world.game_state.core_items.write()[item as usize] = n;
            } else if n > 0 {
                t.inventory.push((item, n));
            }
        }
    }
    put(&world, N, 266, 4);
    put(&world, S, 266, 5);
    for tick in 1..=960 {
        let dt = if tick % 67 == 0 {
            13.75
        } else {
            [1., 0.5, 1.25, 2., 3.][(tick % 5) as usize]
        };
        let enabled = tick % 101 > 9;
        let boost = tick % 163 > 125;
        let allow = tick % 249 < 160;
        let filter = match tick % 203 {
            0..=54 => 5,
            55..=68 => 20,
            _ => -1,
        };
        data.write_f(dt).unwrap();
        for b in [enabled, boost, allow] {
            data.write_bool(b).unwrap();
        }
        data.write_s(filter).unwrap();
        world.wave_rules.write().allow_core_unloaders = allow;
        let mut mask = 0;
        for (i, p) in [N, S].into_iter().enumerate() {
            let open = tick % 151 > 19
                && (tick + i as i32 * 21) % 98 > 15
                && (kind != 1 || tick % 140 > 118);
            if open {
                mask |= 1 << i;
            }
            let mut t = world.tiles.get_mut(&p).unwrap();
            t.stored_amount = i32::from(!open);
            t.stored_item = if open { -1 } else { 20 };
        }
        data.write_b(mask).unwrap();
        if kind == 1 && tick % 57 == 0 {
            let p = neighbors[((tick / 57) % 2) as usize];
            world.tiles.get_mut(&p).unwrap().inventory = vec![(5, 10)];
        }
        {
            let mut t = world.tiles.get_mut(&A).unwrap();
            t.enabled = enabled;
            if boost {
                t.modifiers.apply_boost(1.5, 2.);
            }
            t.modifiers.update(dt);
            t.config = if filter >= 0 {
                sorter_config(filter)
            } else {
                vec![0]
            };
        }
        let before = world.tiles.get(&A).unwrap().transport_progress;
        simulate_unloaders(&world, dt);
        let timer = world.tiles.get(&A).unwrap().transport_progress;
        if !enabled {
            assert_eq!(timer, before, "disabled timer in layout {kind} tick {tick}");
        }
        data.write_f(timer).unwrap();
        for p in [N, S] {
            data.write_s(world.tiles.get(&p).unwrap().stored_item)
                .unwrap();
        }
        for (&p, &b) in neighbors.iter().zip(pair.iter()) {
            for item in MATERIALS {
                let n = if b == 339 || (linked && p == W) {
                    world.game_state.core_items.read()[item as usize]
                } else {
                    inventory_count(&world.tiles.get(&p).unwrap().inventory, item)
                };
                data.write_i(n).unwrap();
            }
        }
        if kind >= 4 {
            for item in MATERIALS {
                crate::network::simulation::campaign::record_deltas(&world, data, item);
            }
        }
        record(data, &world, A, tick);
        if tick % 191 == 0 {
            let json = serde_json::to_vec(world.tiles.get(&A).unwrap().value()).unwrap();
            world
                .tiles
                .insert(A, serde_json::from_slice(&json).unwrap());
        }
    }
}

#[test]
fn unloader_balances_four_neighbors_and_core_access_over_960_ticks() {
    let mut data = vec![];
    for kind in 0..6 {
        run(&mut data, kind);
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(dir).join("unloader.bin"), data).unwrap();
    }
}

#[test]
fn unloader_never_takes_loaded_ammo_or_bypasses_merged_storage_permissions() {
    for b in [270, 278] {
        let world = erekir_test_world();
        let core = (12 << 16) | 16;
        put(&world, core, 339, 1);
        put(&world, W, 345, 2);
        put(&world, A, b, 3);
        put(&world, E, 266, 4);
        world.tiles.get_mut(&A).unwrap().config = sorter_config(0);
        *world.game_state.core_items.write() = vec![16; 22];
        for allow in [false, true] {
            world.wave_rules.write().allow_core_unloaders = allow;
            simulate_unloaders(&world, 6.);
            simulate_erekir_ducts(&world, 6., &Default::default());
            let expected = i32::from(b == 270 && allow);
            assert_eq!(world.tiles.get(&E).unwrap().stored_amount, expected);
            assert_eq!(world.game_state.core_items.read()[0], 16 - expected);
        }
        world.tiles.remove(&W);
        let west = A - (1 << 16);
        put(&world, west, 349, 5);
        put(&world, E, 266, 6);
        let mut turret = world.tiles.get_mut(&west).unwrap();
        assert!(crate::network::buildings::turret::insert(&mut turret, 0));
        drop(turret);
        simulate_unloaders(&world, 6.);
        simulate_erekir_ducts(&world, 6., &Default::default());
        assert_eq!(world.tiles.get(&E).unwrap().stored_amount, 0);
    }
}

/// A permission edit can stop a current supplier immediately. Re-enabling
/// it cannot add a supplier excluded at the last proximity update.
#[test]
fn changed_core_access_waits_for_the_next_proximity_update() {
    use crate::network::{
        buildings::{
            construction::rebuild_footprints,
            placement::{after_placement, remove_building_from_world},
        },
        simulation::campaign,
    };
    let mut data = vec![];
    for block in [270, 278] {
        for linked in [false, true] {
            let world = erekir_test_world();
            campaign::test_base(&world, "serpulo-170");
            world.wave_rules.write().allow_core_unloaders = false;
            let attach = |pos, block, generation| {
                put(&world, pos, block, generation);
                after_placement(&world, pos, &[0]);
            };
            attach(A, block, 1);
            if linked {
                attach(W, 345, 2);
                attach((12 << 16) | 16, 339, 3);
            } else {
                attach(W, 339, 2);
            }
            attach(E, 266, 4);
            world.tiles.get_mut(&A).unwrap().config = sorter_config(0);
            world.game_state.core_items.write()[0] = 300;
            for tick in 1..=480 {
                let enabled = matches!(tick, 30..=185 | 230..=308 | 350..=480);
                world.wave_rules.write().allow_core_unloaders = enabled;
                data.write_bool(enabled).unwrap();
                match tick {
                    100 | 270 | 390 => attach(N, 216, tick as u64),
                    200 | 320 => {
                        remove_building_from_world(&world, N).unwrap();
                    }
                    62 | 188 | 245 | 366 => {
                        let json =
                            serde_json::to_vec(world.tiles.get(&A).unwrap().value()).unwrap();
                        world
                            .tiles
                            .insert(A, serde_json::from_slice(&json).unwrap());
                        rebuild_footprints(&world);
                    }
                    _ => {}
                }
                {
                    let mut t = world.tiles.get_mut(&E).unwrap();
                    t.stored_amount = 0;
                    t.stored_item = -1;
                }
                if block == 270 {
                    simulate_unloaders(&world, 1.);
                } else {
                    simulate_erekir_ducts(&world, 1., &Default::default());
                }
                data.write_f(world.tiles.get(&A).unwrap().transport_progress)
                    .unwrap();
                let received = world.tiles.get(&E).unwrap().stored_amount;
                if block == 278 || !enabled || matches!(tick, 1..=99 | 200..=269 | 320..=389) {
                    assert_eq!(received, 0, "blocked at tick {tick}");
                } else if matches!(tick, 100 | 270 | 390) {
                    assert_eq!(received, 1, "activated at tick {tick}");
                }
                data.write_i(received).unwrap();
                data.write_i(world.game_state.core_items.read()[0]).unwrap();
                campaign::record_deltas(&world, &mut data, 0);
                record(&mut data, &world, A, tick);
            }
            let taken = 300 - world.game_state.core_items.read()[0];
            assert_eq!(taken, if block == 270 { 83 } else { 0 });
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(
            std::path::PathBuf::from(dir).join("unloader-rules.bin"),
            data,
        )
        .unwrap();
    }
}
