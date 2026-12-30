//! StateSnapshot visits teams present at the start of the step, but reads
//! the live core list and ItemModule after all objective scripts.
use super::*;
use crate::network::{
    economy::inventory::items_for_owner_mut, outbound::NOOP, simulation::frame,
    wire::encode::encode_state_snapshot_for, world::team_core_snapshot,
};
use std::sync::atomic::Ordering;

fn stock(w: &DynamicWorld, team: u8) {
    let mut items = items_for_owner_mut(w, team);
    *items = vec![0; 22];
    for id in [0, 8, 21] {
        items[id] = 37 + team as i32 + id as i32;
    }
}

#[test]
fn core_stock_uses_the_present_teams_before_the_update() {
    let mut data = Vec::new();
    let mut totals = [0; 5];
    for team in [0u8, 2, 3, 5, 128, 255] {
        for mode in 0..6u8 {
            for waves in [false, true] {
                let mut w = authority_world();
                w.floors.fill(33);
                w.core_position = -1;
                w.strategy.map_has_cores = true;
                let command = match mode {
                    4 => "setblock block @air 30 15 0 0".to_string(),
                    5 => format!("setblock block @core-foundation 30 15 {team} 0"),
                    _ => format!("setblock block @core-shard 30 15 {team} 0"),
                };
                let rules=serde_json::json!({
                    "waveTeam":2,"canGameOver":false,"waves":waves,"waveTimer":false,
                    "winWave":0,"unitCap":100,"damageExplosions":false,"coreIncinerates":false,
                    "objectives":[{"class":"Timer","duration":2,"parents":[],"completionLogicCode":command}]
                }).to_string();
                *w.wave_rules.write() = parse_wave_rules(&rules);
                place(&w, WEST, 339, 1);
                stock(&w, 1);
                match mode {
                    1 => place(&w, (16 << 16) | 16, 216, team),
                    2 => {
                        spawn_unit_world(&w, 20, team, 128., 128., 0.).unwrap();
                    }
                    3..=5 => {
                        place(
                            &w,
                            if mode == 3 { (25 << 16) | 28 } else { EAST },
                            339,
                            team,
                        );
                        stock(&w, team);
                    }
                    _ => {}
                }
                *w.game_state.wave_time.write() = 900.;
                data.write_typeio_string(Some(&rules)).unwrap();
                data.write_b(team).unwrap();
                data.write_b(mode).unwrap();
                for tick in 1..=5 {
                    let paused = (3..=4).contains(&tick);
                    w.game_state.is_paused.store(paused, Ordering::Relaxed);
                    if paused {
                        frame::paused(&w, &NOOP);
                    } else {
                        *w.game_state.simulation_time.write() += 1.;
                        frame::update(&w, &NOOP, 1.);
                    }
                    let payload = encode_state_snapshot_for(&w.game_state, Some(&w)).unwrap();
                    let cores = team_core_snapshot(&w, team).len() as u8;
                    data.write_b(cores).unwrap();
                    data.write_s(payload.len() as i16).unwrap();
                    data.extend_from_slice(&payload);
                    totals[tick - 1] += usize::from(payload[37]);
                }
            }
        }
    }
    assert_eq!(totals, [108, 121, 121, 121, 132]);
    // The generated call uses one unsigned byte for the number of teams.
    // A world with every team therefore has a leading zero *and* all modules.
    let mut w = authority_world();
    w.width = 80;
    w.height = 80;
    w.core_position = -1;
    w.strategy.map_has_cores = true;
    for team in 0u8..=255 {
        let x = 2 + 4 * i32::from(team % 16);
        let y = 2 + 4 * i32::from(team / 16);
        place(&w, (x << 16) | y, 339, team);
        stock(&w, team);
        if team >= 254 {
            let packet = encode_state_snapshot_for(&w.game_state, Some(&w)).unwrap();
            assert_eq!(packet[37], team.wrapping_add(1));
            assert_eq!(packet.len(), 38 + 21 * (1 + usize::from(team)));
            data.write_s(packet.len() as i16).unwrap();
            data.extend_from_slice(&packet);
        }
    }
    coreless(&mut data);
    if let Some(dir) = std::env::var_os("OXIDE_CORE_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("core-clock.bin"), data).unwrap();
    }
}

// A real MSAV without cores has an origin for spawn fallback and zero
// health. A legacy checkpoint without the registry can have a live core
// at that very same coordinate.
#[test]
fn state_snapshot_distinguishes_an_empty_map_from_a_legacy_core_at_the_origin() {
    let mut w = authority_world();
    w.core_position = 0;
    stock(&w, 1);
    for (health, count) in [(0., 0), (100., 1), (0., 0)] {
        *w.game_state.core_health.write() = health;
        let packet = encode_state_snapshot_for(&w.game_state, Some(&w)).unwrap();
        assert_eq!(packet[37], count);
        assert_eq!(packet.len(), 38 + 21 * usize::from(count));
    }
}

fn coreless(data: &mut Vec<u8>) {
    use crate::network::buildings::construction::replacement::set_block;
    let mut totals = (0, 0, 0);
    for team in [0u8, 1, 2, 3, 128, 255] {
        for flags in 0..8 {
            let mut w = authority_world();
            w.core_position = 0;
            *w.game_state.core_health.write() = 0.;
            w.floors.fill(33);
            // A retained loadout by itself must not be visible.
            stock(&w, 1);
            let waves = flags & 1 != 0;
            let pvp = flags & 2 != 0;
            let wall = flags & 4 != 0;
            *w.wave_rules.write() = parse_wave_rules(
                &serde_json::json!({"waves":waves, "pvp":pvp, "waveTeam":2,
                    "waveTimer":false, "canGameOver":false})
                .to_string(),
            );
            if wall {
                place(&w, (16 << 16) | 16, 216, team);
            }
            for step in 0..7 {
                match step {
                    2 => {
                        set_block(&w, WEST, 339, team, 0).unwrap();
                        stock(&w, team);
                    }
                    5 => set_block(&w, WEST, 0, 0, 0).unwrap(),
                    _ => {}
                }
                let paused = matches!(step, 0 | 2 | 3 | 5);
                w.game_state.is_paused.store(paused, Ordering::Relaxed);
                if paused {
                    frame::paused(&w, &NOOP);
                } else {
                    *w.game_state.simulation_time.write() += 1.;
                    frame::update(&w, &NOOP, 1.);
                }
                let packet = encode_state_snapshot_for(&w.game_state, Some(&w)).unwrap();
                totals.0 += 1;
                totals.1 += usize::from(packet[37]);
                totals.2 += packet.len() - 37;
                data.write_s(packet.len() as i16).unwrap();
                data.extend_from_slice(&packet);
            }
        }
    }
    assert_eq!(totals, (336, 100, 2436));
}
