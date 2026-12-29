//! CommandAI searches for enemies during the same turn as a payload order.
use super::*;
use crate::{
    compat_target::SimulationVersion,
    game::{mounts::weapon_mounts, unit_types::unit_type_allows_command},
    network::{combat::aim, simulation::simulate_allied_units, units::wave_tests::focus},
};

#[test]
fn armed_carriers_scan_hold_pursue_and_resume_while_following_cargo_routes() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut cases = 0;
        let mut triggers = 0;
        for kind in [22, 23, 24, 52, 54] {
            for command in 5..=9 {
                if !unit_type_allows_command(kind, command) {
                    continue;
                }
                for mode in 0..4 {
                    cases += 1;
                    triggers += route(&mut data, version, kind, command, mode);
                }
            }
        }
        assert_eq!((cases, triggers), (100, 1560));
        if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
            let path =
                std::path::Path::new(&dir).join(format!("armed-cargo-{}.bin", version.name()));
            std::fs::write(path, data).unwrap();
        }
    }
}

fn route(data: &mut Vec<u8>, version: SimulationVersion, kind: i16, command: u8, mode: u8) -> i32 {
    let mut triggers = 0;
    let mut w = authority_world();
    w.game_state.simulation_version = version;
    w.wave_rules.write().waves_enabled = true;
    w.floors.fill(33);
    let id = spawn_unit_world(&w, kind, 1, 76., 150., 15.).unwrap();
    let foe = spawn_unit_world(&w, 0, 2, 140., 185., 0.).unwrap();
    let mut order = fresh_command_order(id, command);
    order.target_x = Some(262.);
    order.target_y = Some(161.);
    if mode > 0 {
        order.stances = 1 << 1;
    }
    if mode > 1 {
        order.stances |= 1 << 3;
    }
    if mode > 2 {
        order.stances |= 1 << 2;
    }
    w.unit_orders.insert(id, order);
    data.write_s(kind).unwrap();
    data.write_b(command).unwrap();
    data.write_b(mode).unwrap();
    data.write_i(id).unwrap();
    data.write_i(foe).unwrap();
    for tick in 1..=180 {
        *w.game_state.simulation_time.write() = 1000. + tick as f32;
        w.game_state
            .world_ticks
            .store(tick as u64, Ordering::Relaxed);
        if tick == 91 {
            w.enemies.remove(&foe);
            w.unregister_unit_group(foe);
        } else if let Some(mut t) = w.enemies.get_mut(&foe) {
            t.x = 140. + (tick % 40) as f32 * 0.75;
            t.y = 185. - (tick % 64) as f32 * 0.25;
            data.write_f(t.x).unwrap();
            data.write_f(t.y).unwrap();
        }
        collision::sample_motion(&w, 1.);
        simulate_payload_carriers(&w, &NOOP, 1.);
        simulate_allied_units(&w, &NOOP, 1.);
        focus::finish(&w, id, kind);
        let u = w.enemies.get(&id).unwrap().clone();
        focus::write_pose(data, &w, &u, tick);
        let o = w.unit_orders.get(&id).unwrap().clone();
        data.write_i(if o.target_kind == 2 { o.target_id } else { -1 })
            .unwrap();
        data.write_b(o.queue.len() as u8).unwrap();
        let firing = aim::firing(&w, &u, None);
        triggers += i32::from(firing);
        data.write_bool(firing).unwrap();
        let (x, y) = aim::focus(&w, id, None);
        for v in [
            u.x,
            u.y,
            u.velocity_x,
            u.velocity_y,
            u.rotation,
            o.target_x.unwrap_or(-1.),
            o.target_y.unwrap_or(-1.),
            x,
            y,
        ] {
            data.write_f(v).unwrap();
        }
        let arm = w.game_state.extras.weapons.get(&id);
        for weapon in weapon_mounts(kind) {
            let cmd = arm
                .as_ref()
                .map(|w| w.mounts[weapon.index as usize].command)
                .unwrap_or_default();
            data.write_bool(cmd.shoot).unwrap();
            data.write_bool(cmd.rotate).unwrap();
            data.write_f(cmd.aim.0).unwrap();
            data.write_f(cmd.aim.1).unwrap();
        }
        drop(arm);
        // Keep the same controlled threat on both sides.
        w.projectiles.clear();
        if w.enemies.len() > 1 + usize::from(tick < 91) {
            for child in w.active_unit_ids() {
                if child != id && child != foe {
                    assert_eq!(w.enemies.remove(&child).unwrap().1.entity_class, 39);
                    w.unregister_unit_group(child);
                }
            }
        }
    }

    triggers
}
