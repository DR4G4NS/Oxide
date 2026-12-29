//! Logic counts the wave team before any objective script or unit turn.
//! The state sent after that update carries this same count until the next
//! sample, even if an objective has spawned a unit or a Dagger has drowned.
use super::*;
use crate::network::{
    combat::enemy::hostile_unit_count, outbound::NOOP, simulation::frame,
    wire::encode::encode_state_snapshot_for,
};
use std::sync::atomic::Ordering;

#[test]
fn wave_clock_and_state_snapshot_share_the_pre_update_enemy_count() {
    let mut data = Vec::new();
    let mut totals = [0; 4];
    for wave in [2u8, 3] {
        for initial in 0..4u8 {
            for add in 0..4u8 {
                for pause in [false, true] {
                    let mut w = authority_world();
                    w.floors.fill(33);
                    w.floors[16 * 40 + 16] = 21;
                    w.core_position = -1;
                    let script = match add {
                        0 => String::new(),
                        1 => format!("spawn @mono 32 30 0 {wave} result false"),
                        2 => format!("spawn @dagger 32 30 0 {wave} result false"),
                        _ => format!("spawn @dagger 32 30 0 {} result false", 5 - wave),
                    };
                    let rules=serde_json::json!({
                        "waveTeam":wave,"canGameOver":false,"waves":true,"waveTimer":true,
                        "waitEnemies":true,"winWave":0,"unitCap":100,"damageExplosions":false,
                        "objectives":[{"class":"Timer","duration":1,"parents":[],"completionLogicCode":script}]
                    }).to_string();
                    *w.wave_rules.write() = parse_wave_rules(&rules);
                    place(&w, WEST, 339, 1);
                    *items_for_team_mut(&w, 1) = vec![0; 22];
                    w.game_state.wave.store(3, Ordering::Relaxed);
                    *w.game_state.wave_time.write() = 900.;
                    data.write_typeio_string(Some(&rules)).unwrap();
                    data.write_b(initial).unwrap();
                    data.write_bool(pause).unwrap();
                    if initial != 0 {
                        let kind = if initial == 1 { 20 } else { 0 };
                        let id = spawn_unit_world(&w, kind, wave, 128., 128., 0.).unwrap();
                        w.enemies.get_mut(&id).unwrap().drown_progress =
                            if initial == 2 { 0.9989 } else { 0. };
                    }
                    for tick in 1..=6 {
                        let paused = pause && (2..=3).contains(&tick);
                        w.game_state.is_paused.store(paused, Ordering::Relaxed);
                        let before = hostile_unit_count(&w);
                        if paused {
                            frame::paused(&w, &NOOP);
                        } else {
                            *w.game_state.simulation_time.write() += 1.;
                            frame::update(&w, &NOOP, 1.);
                        }
                        let after = hostile_unit_count(&w);
                        let payload = encode_state_snapshot_for(&w.game_state, Some(&w)).unwrap();
                        let count = u32::from_be_bytes(payload[8..12].try_into().unwrap());
                        totals[0] += i32::from(before != after);
                        totals[1] += i32::from(count != before);
                        totals[2] += i32::from(paused);
                        totals[3] += count as i32;
                        data.write_i(after as i32).unwrap();
                        data.write_s(payload.len() as i16).unwrap();
                        data.extend_from_slice(&payload);
                    }
                }
            }
        }
    }
    assert_eq!(totals, [24, 0, 64, 192]);
    if let Some(dir) = std::env::var_os("OXIDE_CORE_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("hostile-clock.bin"), data).unwrap();
    }
}
