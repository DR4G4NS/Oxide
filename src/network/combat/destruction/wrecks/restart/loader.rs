//! A powered loader can replace its dead drone while the old hull is
//! still falling. An MSAV read restores its CargoAI and clears dead.
use super::*;
use crate::network::{
    buildings::construction::block_footprint,
    economy::{inventory_count, simulate_repair_and_cargo},
    units::tether,
    world::DynamicTile,
};
use std::collections::HashMap;

const HOME: i32 = (12 << 16) | 12;
const PAD: i32 = (17 << 16) | 12;

fn source(mode: u8) -> (Vec<u8>, i32) {
    let (mut base, _) = test_world();
    base.floors.fill(33);
    base.wave_rules.write().unit_cap = 100;
    base.wave_rules.write().unit_crash_damage_multiplier = 0.;
    let full = matches!(mode, 2 | 3);
    let id = spawn_unit_world(&base, 62, 1, if full { 132. } else { 96. }, 96., 90.).unwrap();
    for (position, block) in [(HOME, 281), (PAD, 282)] {
        let mut t = DynamicTile {
            position,
            block,
            team: 1,
            enabled: true,
            health: crate::game::content::block_health(block),
            occupied: block_footprint(&base, position, block).unwrap(),
            stored_item: -1,
            stored_liquid: -1,
            ..Default::default()
        };
        if block == 281 {
            t.stored_amount = id;
            if !full {
                t.inventory = vec![(1, 41)];
            }
            assert!(tether::claim(&base, &t, id, 62));
        } else {
            t.stored_item = if mode == 3 { 4 } else { 1 };
        }
        base.tiles.insert(position, t);
    }
    {
        let mut u = base.enemies.get_mut(&id).unwrap();
        u.elevation = 0.875;
        u.velocity_x = 0.28125;
        u.velocity_y = -0.0625;
        if full {
            u.items = vec![(1, 33)];
        }
        if !matches!(mode, 0 | 6 | 7) {
            u.health = -11.5;
        }
    }
    (save_msav_world(&base).unwrap(), id)
}

fn trace(bytes: &[u8], mode: u8, id: i32, reload: bool) -> (Vec<u8>, i32) {
    let mut w = load_msav_world(bytes, "loader").unwrap();
    if matches!(mode, 0 | 6 | 7) {
        w.enemies.get_mut(&id).unwrap().health = -11.5;
        kill_enemy(&w, &NOOP, id);
    }
    assert!(!w.enemies.contains_key(&id));
    assert_eq!(w.synced_units().len(), 1);
    let mut data = Vec::new();
    let mut tick = 0;
    loop {
        if tick == 11 && mode >= 4 {
            let mut home = w.tiles.get_mut(&HOME).unwrap();
            if mode.is_multiple_of(2) {
                home.generation += 1;
                home.stored_amount = -1;
                home.inventory.clear();
            } else {
                home.team = 2;
            }
        }
        if reload && matches!(tick, 3 | 11 | 33) {
            w = std::sync::Arc::new(restarted(&w, "loader", bytes));
        }
        if tick > 0 {
            *w.game_state.simulation_time.write() = 1000. + tick as f32;
            advance_destruction(&w, &NOOP, 1.);
            simulate_repair_and_cargo(&w, &NOOP, 1., &HashMap::new());
        }
        sample(&w, &mut data);
        let home = w.tiles.get(&HOME).unwrap().clone();
        data.write_i(home.stored_amount).unwrap();
        data.write_i(inventory_count(&home.inventory, 1)).unwrap();
        let on_pad = inventory_count(&w.tiles.get(&PAD).unwrap().inventory, 1);
        data.write_i(on_pad).unwrap();
        if w.synced_units().is_empty() {
            assert_eq!(tick, if mode >= 4 { 11 } else { 49 }, "mode={mode}");
            assert_eq!(home.stored_amount, -1, "mode={mode}");
            if mode == 1 {
                assert_eq!(on_pad, 41);
            }
            if mode == 2 {
                assert_eq!(on_pad, 33);
            }
            break;
        }
        tick += 1;
        assert!(tick < 60);
    }
    (data, tick)
}

#[test]
fn manifold_tether_observes_original_loader_through_death_and_native_descent() {
    let dir = std::env::var_os("OXIDE_FALL_LOADER").map(PathBuf::from);
    let mut ticks = 0;
    for mode in 0..8 {
        let (bytes, id) = source(mode);
        let (data, steps) = trace(&bytes, mode, id, false);
        let (other, again) = trace(&bytes, mode, id, true);
        assert_eq!(steps, again);
        assert_eq!(data.len(), other.len());
        if let Some(i) = data.iter().zip(&other).position(|(a, b)| a != b) {
            panic!(
                "mode={mode} byte={i} before={} resumed={}",
                data[i], other[i]
            );
        }
        if let Some(dir) = &dir {
            fs::write(dir.join(format!("loader-{mode}.msav")), bytes).unwrap();
            fs::write(dir.join(format!("loader-{mode}.bin")), data).unwrap();
        }
        ticks += steps;
    }
    assert_eq!(ticks, 240);
}
