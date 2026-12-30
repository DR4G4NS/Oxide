//! Select targets during a mining and delivery cycle. The enemy never
//! fires back, so a shot cannot shorten the comparison.
mod lift;
use super::*;
use crate::network::{
    combat::aim,
    simulation::{simulate_allied_units, units::finish_elevation},
};

#[test]
fn miner_weapons_track_an_approaching_enemy_without_interrupting_work() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = vec![];
        let mut triggers = 0;
        for kind in [6, 7, 20, 21, 22, 35, 36, 37] {
            for hold in [false, true] {
                triggers += route(&mut data, version, kind, hold);
            }
        }
        assert_eq!(triggers, 3044, "{version:?}");
        if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("armed-miners-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}

fn route(data: &mut Vec<u8>, version: SimulationVersion, kind: i16, hold: bool) -> i32 {
    let mut w = authority_world();
    w.game_state.simulation_version = version;
    w.wave_rules.write().waves_enabled = true;
    w.floors.fill(33);
    w.overlays[26 * 40 + 36] = 168;
    *w.game_state.core_items.write() = vec![0; 22];
    place(&w, (20 << 16) | 20, 339, 1);
    let id = spawn_unit_world(&w, kind, 1, 170., 192., 110.).unwrap();
    let foe = spawn_unit_world(&w, 0, 2, 208., 245., 0.).unwrap();
    let mut order = fresh_command_order(id, 4);
    if hold {
        order.stances = 1 << 1;
    }
    w.unit_orders.insert(id, order);
    data.write_s(kind).unwrap();
    data.write_bool(hold).unwrap();
    data.write_i(id).unwrap();
    data.write_i(foe).unwrap();
    w.game_state.extras.destruction.lock().rand =
        crate::engine::arc_rand::ArcRand::new(711 + i64::from(kind));
    let mut triggers = 0;
    for tick in 1..=360 {
        *w.game_state.simulation_time.write() = 1000. + tick as f32;
        w.game_state
            .world_ticks
            .store(tick as u64, Ordering::Relaxed);
        if tick == 241 {
            w.enemies.remove(&foe);
            w.unregister_unit_group(foe);
        } else if let Some(mut t) = w.enemies.get_mut(&foe) {
            t.x = 208. + (tick % 40) as f32 * 0.75;
            t.y = 245. - (tick % 64) as f32 * 0.25;
            data.write_f(t.x).unwrap();
            data.write_f(t.y).unwrap();
        }
        collision::sample_motion(&w, 1.);
        mining::advance_mining_transfers(&w, 1.);
        simulate_allied_units(&w, &NOOP, 1.);
        finish_elevation(&w, 1.);
        focus::finish(&w, id, kind);
        let u = w.enemies.get(&id).unwrap().clone();
        let fire = aim::firing(&w, &u, None);
        let (x, y) = aim::focus(&w, id, None);
        triggers += i32::from(fire);
        focus::write_pose(data, &w, &u, tick);
        data.write_bool(fire).unwrap();
        for v in [
            x,
            y,
            u.x,
            u.y,
            u.velocity_x,
            u.velocity_y,
            u.rotation,
            u.mine_progress,
            u.elevation,
        ] {
            data.write_f(v).unwrap();
        }
        data.write_i(
            w.mono_mining_targets
                .get(&id)
                .unwrap()
                .mine_tile
                .unwrap_or(-1),
        )
        .unwrap();
        data.write_i(w.game_state.core_items.read()[1]).unwrap();
        let weapons = w.game_state.extras.weapons.get(&id);
        for mount in weapon_mounts(kind) {
            let cmd = weapons
                .as_ref()
                .map(|a| a.mounts[mount.index as usize].command)
                .unwrap_or_default();
            data.write_bool(cmd.shoot).unwrap();
            data.write_bool(cmd.rotate).unwrap();
            data.write_f(cmd.aim.0).unwrap();
            data.write_f(cmd.aim.1).unwrap();
        }
        drop(weapons);
        w.projectiles.clear();
    }
    triggers
}
