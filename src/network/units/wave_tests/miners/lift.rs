//! A MinerAI can return before the boost decision. Check the miner's
//! own weapons on both sides of a stalled or resumed shift.
//! Modes 0–3 cover ordinary mining, absent or full core, and disabled mining.
//! Modes 4–7 toggle storage, empty a returning miner, omit the ore or pause.
//! Modes 8–11 supply a full load without ore, give copper before or during
//! lead mining and send a loaded miner to a core with incineration enabled.
use super::*;
use crate::network::{core_inventory::core_item_capacity, simulation::units::finish_elevation};

fn sample(
    data: &mut Vec<u8>,
    version: SimulationVersion,
    kind: i16,
    initial: f32,
    mode: u8,
) -> [usize; 5] {
    let mut w = authority_world();
    w.game_state.simulation_version = version;
    w.floors.fill(33);
    w.wave_rules.write().waves_enabled = true;
    w.wave_rules.write().core_incinerates = mode == 11;
    if !matches!(mode, 6 | 8) {
        w.overlays[24 * 40 + 29] = 168;
    }
    *w.game_state.core_items.write() = vec![0; 22];
    if mode == 1 {
        *w.game_state.core_health.write() = 0.;
    } else {
        place(&w, (20 << 16) | 20, 339, 1);
    }
    let id = spawn_unit_world(&w, kind, 1, 192., 192., 0.).unwrap();
    let foe = spawn_unit_world(&w, 0, 2, 236., 192., 0.).unwrap();
    w.enemies.get_mut(&id).unwrap().elevation = initial;
    w.unit_orders.insert(id, fresh_command_order(id, 4));
    let cap = core_item_capacity(&w, 1);
    let stack = unit_stats(kind).unwrap().item_capacity;
    data.write_s(kind).unwrap();
    data.write_b(mode).unwrap();
    data.write_i(id).unwrap();
    data.write_i(foe).unwrap();
    data.write_f(initial).unwrap();
    w.game_state.extras.destruction.lock().rand =
        crate::engine::arc_rand::ArcRand::new(711 + i64::from(kind));
    *w.game_state.simulation_time.write() = 1000.;
    let mut counts = [0; 5];
    for step in 0..96 {
        let dt = [0.25, 0.75, 1.25, 1.75][step % 4];
        let deposit = match (mode, step) {
            (2 | 11, 0) | (4, 3 | 55) => cap,
            (4, 18 | 81) => 0,
            _ => -1,
        };
        if deposit >= 0 {
            w.game_state.core_items.write()[1] = deposit;
        }
        let amount = match (mode, step) {
            (5, 0 | 53) | (8 | 11, 0) => stack,
            (9, 0) | (10, 15 | 76) => 2,
            (5, 1 | 54) => 0,
            _ => -1,
        };
        if amount >= 0 {
            w.enemies
                .get_mut(&id)
                .unwrap()
                .set_stack(i16::from(!matches!(mode, 9 | 10)), amount);
        }
        let enabled = mode != 3 && !(mode == 7 && matches!(step,4..=18|60..=75));
        w.wave_rules.write().unit_mine_speed_multiplier = f32::from(enabled);
        data.write_f(dt).unwrap();
        data.write_i(deposit).unwrap();
        data.write_i(amount).unwrap();
        data.write_bool(enabled).unwrap();
        *w.game_state.simulation_time.write() += dt;
        w.game_state
            .world_ticks
            .store((step + 1) as u64, Ordering::Relaxed);
        mounts::advance_scheduled(&w, &NOOP, dt);
        collision::sample_motion(&w, dt);
        mining::advance_mining_transfers(&w, dt);
        simulate_allied_units(&w, &NOOP, dt);
        finish_elevation(&w, dt);
        let u = w.enemies.get(&id).unwrap().clone();
        let tile = w.mono_mining_targets.get(&id).unwrap().mine_tile;
        let firing = aim::firing(&w, &u, None);
        data.write_bool(firing).unwrap();
        data.write_i(tile.unwrap_or(-1)).unwrap();
        data.write_i(u.items.iter().map(|v| v.1).sum()).unwrap();
        data.write_i(w.game_state.core_items.read()[1]).unwrap();
        data.write_i(w.game_state.core_items.read()[0]).unwrap();
        for v in [
            u.elevation,
            u.x,
            u.y,
            u.velocity_x,
            u.velocity_y,
            u.rotation,
            u.mine_progress,
        ] {
            data.write_f(v).unwrap();
        }
        counts[0] += 1;
        counts[1] += usize::from(u.elevation >= 0.09);
        counts[2] += usize::from(tile.is_some());
        counts[3] += usize::from(firing);
        if let Some(guns) = w.game_state.extras.weapons.get(&id) {
            for m in &guns.mounts {
                data.write_f(m.warmup).unwrap();
                data.write_f(m.reload).unwrap();
                data.write_i(m.shots).unwrap();
                if step == 95 {
                    counts[4] += m.shots as usize;
                }
            }
        }
    }
    counts
}

#[test]
fn interrupted_miners_retain_height_and_check_weapons_after_boost() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut counts = [0; 5];
        for kind in [6, 7, 20, 21, 22] {
            let heights: &[f32] = if kind < 20 { &[0., 0.08, 0.5] } else { &[1.] };
            for &height in heights {
                for mode in 0..12 {
                    let trace = sample(&mut data, version, kind, height, mode);
                    for (n, v) in counts.iter_mut().zip(trace) {
                        *n += v;
                    }
                }
            }
        }
        assert_eq!(counts, [10368, 9179, 5625, 7716, 184], "{}", version.name());
        if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("miner-lift-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}
