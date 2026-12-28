use super::*;
use crate::network::{
    buildings::driver::Driver,
    codec::Writes,
    combat::{contacts, destruction::begin_unit_frame, projectiles, simulate_projectiles, tests},
    economy::{inventory_add, inventory_count},
    outbound::NOOP,
    world::DynamicTile,
};

const A: i32 = (5 << 16) | 10;
const B: i32 = (27 << 16) | 10;
const WALL: i32 = (10 << 16) | 10;

fn receiver(generation: u64) -> DynamicTile {
    DynamicTile {
        position: B,
        block: 271,
        team: 1,
        generation,
        health: 300.,
        occupied: vec![B],
        ..Default::default()
    }
}

fn stock(mode: u8) -> Load {
    let mut items = [0; 22];
    if mode >= 10 {
        items[0] = 20;
        items[if mode == 11 { 12 } else { 14 }] = 100;
    } else {
        items[0] = 35;
        items[1] = 18;
    }
    Load {
        target: B,
        generation: 19,
        items,
    }
}

#[test]
fn mass_driver_bolts_hit_air_ground_and_shields_or_deliver_once() {
    let mut bytes = vec![];
    let mut impacts = 0;
    let mut landed = 0;
    for scale in [1., 1.5, 0.75] {
        for mode in 0..13 {
            let (w, _) = tests::test_world();
            *w.game_state.core_health.write() = 0.;
            w.wave_rules.write().block_damage_multiplier = 1.25;
            w.wave_rules.write().damage_explosions = mode != 12;
            let mut receiver_tile = receiver(19);
            if mode == 7 {
                inventory_add(&mut receiver_tile.inventory, 2, 227);
            }
            w.tiles.insert(B, receiver_tile);
            tests::insert_wall_at_team(&w, WALL, 216, 2, 320.);
            let mut u = tests::enemy_unit(43);
            u.x = 128.;
            u.y = if matches!(mode,1..=3|10..=12) {
                80.
            } else {
                120.
            };
            if mode == 2 {
                u.unit_type = 15;
                u.elevation = 1.;
            }
            if mode == 3 {
                u.team = 1;
            }
            u.shield = 9.;
            u.health = 10000.;
            crate::network::units::StatusContainer::refresh_status_aggregate(&mut u);
            w.enemies.insert(u.id, u);
            let load = stock(mode);
            bytes.write_b(mode).unwrap();
            bytes.write_f(scale).unwrap();
            bytes.extend(load.items);
            w.game_state.extras.destruction.lock().rand.set_seed(1111);
            *w.game_state.simulation_time.write() = 240.;
            launch(&w, A, 1, scale, load);
            let mut strikes = 0;
            let mut deliveries = 0;
            let mut last_load = 0;
            let mut hp = 10000.;
            let mut saved = false;
            for tick in 1..=300 {
                let delta = if mode == 9 { 8.5 } else { 1. };
                let next = w.game_state.simulation_time.read().to_owned() + delta;
                *w.game_state.simulation_time.write() = next;
                begin_unit_frame(&w, &NOOP, delta);
                if tick == 3 {
                    let id = *w
                        .projectiles
                        .iter()
                        .find(|q| q.bullet_id == ID)
                        .unwrap()
                        .key();
                    match mode {
                        4 => contacts::damage(&w, &NOOP, id, 11.),
                        5 => contacts::damage(&w, &NOOP, id, 999.),
                        6 => {
                            let p = contacts::intercept(&w, id, true).unwrap();
                            projectiles::absorb(&w, &NOOP, &p, p.segment(0.).0);
                        }
                        8 => {
                            w.tiles.insert(B, receiver(20));
                        }
                        _ => {}
                    }
                }
                simulate_projectiles(&w, &NOOP, delta);
                if tick == if mode == 9 { 2 } else { 4 } {
                    let checkpoint = capture(&w);
                    if !checkpoint.is_empty() {
                        assert!(checkpoint[0].valid(w.width, w.height));
                        let raw = serde_json::to_vec(&checkpoint).unwrap();
                        w.projectiles.clear();
                        restore_driver_bolts(&w, serde_json::from_slice(&raw).unwrap());
                        saved = true;
                    }
                }
                let u = w.enemies.get(&43).unwrap().clone();
                if u.health < hp {
                    strikes += 1;
                }
                hp = u.health;
                let site = w.tiles.get(&B).unwrap().clone();
                let total: i32 = site
                    .inventory
                    .iter()
                    .filter(|i| i.0 != 2)
                    .map(|i| i.1)
                    .sum();
                if total > last_load {
                    deliveries += 1;
                }
                last_load = total;
                bytes.write_f(u.health).unwrap();
                bytes.write_f(u.shield).unwrap();
                bytes.write_f(w.tiles.get(&WALL).unwrap().health).unwrap();
                bytes.write_f(Driver::of(&site).reload).unwrap();
                for item in [0, 1, 2, 12, 14] {
                    bytes
                        .write_i(inventory_count(&site.inventory, item))
                        .unwrap();
                }
                let bolts: Vec<_> = w
                    .projectiles
                    .iter()
                    .filter(|p| p.bullet_id == ID)
                    .map(|e| e.clone())
                    .collect();
                assert!(bolts.len() <= 1);
                bytes.write_bool(!bolts.is_empty()).unwrap();
                if let Some(p) = bolts.first() {
                    let m = p.motion.unwrap();
                    for v in [m.x, m.y, m.age, m.vx, m.vy, p.damage, p.total_ticks] {
                        bytes.write_f(v).unwrap();
                    }
                }
                bytes.write_i(w.projectiles.len() as i32).unwrap();
                bytes
                    .write_l(
                        w.game_state
                            .extras
                            .destruction
                            .lock()
                            .rand
                            .clone()
                            .next_long(),
                    )
                    .unwrap();
            }
            assert_eq!(saved, !matches!(mode, 5 | 6), "mode {mode} scale {scale}");
            assert_eq!(
                deliveries,
                usize::from(matches!(mode, 0 | 3 | 4 | 7 | 9)),
                "mode {mode} scale {scale}"
            );
            assert_eq!(
                strikes > 0,
                matches!(mode, 1 | 2 | 10..=12),
                "mode {mode} scale {scale}"
            );
            assert!(w.projectiles.iter().all(|p| p.bullet_id != ID));
            impacts += usize::from(strikes > 0);
            landed += deliveries;
        }
    }
    assert_eq!((landed, impacts), (15, 15));
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(
            std::path::PathBuf::from(dir).join("driver-bolts.bin"),
            bytes,
        )
        .unwrap();
    }
}

#[test]
fn mass_driver_json_reopens_live_cargo_and_accepts_legacy_deliveries() {
    use crate::network::{
        buildings::{block_footprint, driver},
        wire::persistence::{apply_loaded_tiles, load_tiles, persist_tiles},
    };
    let path = std::path::PathBuf::from(format!("target/driver-{}.json", std::process::id()));
    let (w, _) = tests::test_world();
    let mut tile = receiver(19);
    tile.occupied = block_footprint(&w, B, 271).unwrap();
    w.tiles.insert(B, tile);
    launch(&w, A, 1, 1., stock(0));
    for _ in 0..8 {
        simulate_projectiles(&w, &NOOP, 1.);
    }
    persist_tiles(
        &path,
        &w.tiles,
        &w.game_state,
        &w.enemies,
        &w.base_buildings,
        &w.player_profiles,
        &w.building_commands,
        &w.unit_orders,
        &w.team_build_plans.read(),
        &w,
        &w.logic_flags,
        &w.puddles,
        String::new(),
    )
    .unwrap();
    let size = Some((w.width, w.height));
    let saved = load_tiles(&path, size).unwrap();
    assert_eq!(saved.driver_bolts.len(), 1);
    let (resumed, _) = tests::test_world();
    apply_loaded_tiles(&resumed, &saved);
    restore_driver_bolts(&resumed, saved.driver_bolts);
    for _ in 0..64 {
        for world in [&w, &resumed] {
            simulate_projectiles(world, &NOOP, 1.);
        }
        assert_eq!(w.projectiles.len(), resumed.projectiles.len());
        assert_eq!(
            w.tiles.get(&B).unwrap().inventory,
            resumed.tiles.get(&B).unwrap().inventory
        );
    }
    assert_eq!(resumed.tiles.get(&B).unwrap().inventory, [(0, 35), (1, 18)]);
    let mut state: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let write =
        |s: &serde_json::Value| std::fs::write(&path, serde_json::to_vec(s).unwrap()).unwrap();
    state["driver_bolts"][0]["cargo"]["items"][0] = 200.into();
    write(&state);
    assert!(load_tiles(&path, size).is_err());
    state.as_object_mut().unwrap().remove("driver_bolts");
    write(&state);
    assert!(
        load_tiles(&path, size).is_err(),
        "a modern slot requires its cargo"
    );
    // Legacy receiver timers predate both per-flight records.
    state.as_object_mut().unwrap().remove("combat");
    state["tiles"][0]["mass_driver_incoming"] = serde_json::json!([[A, 2, 13, 3.0]]);
    write(&state);
    let old = load_tiles(&path, size).unwrap();
    assert!(old.driver_bolts.is_empty());
    apply_loaded_tiles(&resumed, &old);
    for _ in 0..2 {
        driver::advance(&resumed, 1., &Default::default());
    }
    assert!(resumed.tiles.get(&B).unwrap().inventory.is_empty());
    for _ in 0..3 {
        driver::advance(&resumed, 1., &Default::default());
    }
    assert_eq!(resumed.tiles.get(&B).unwrap().inventory, [(2, 13)]);
    std::fs::remove_file(path).unwrap();
}
