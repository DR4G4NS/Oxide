//! Check the actual sources of Pathfinder's multi-source field. The Java
//! side asks the original EnemyCoreField for its cells before expansion.
use super::*;
use crate::network::{
    buildings::construction::replacement::set_network_block, codec::Writes,
    combat::tests::test_world,
};
use std::sync::atomic::Ordering;

const TYPES: [i16; 8] = [345, 308, 426, 181, 384, 306, 315, 325];

#[test]
fn random_ground_fields_choose_one_live_group_plus_all_enemy_core_tiles() {
    let mut data = Vec::new();
    let mut totals = [0usize; 3];
    for layout in 0..5 {
        let (mut w, _) = test_world();
        w.floors.fill(33);
        w.core_position = (3 << 16) | 3;
        w.strategy.map_has_cores = true;
        let mut entries = vec![(339, 1u8, 0u8), (339, 2, 0), (339, 0, 0), (339, 5, 0)];
        match layout {
            0 => {}
            1 | 2 => {
                for (i, block) in TYPES.into_iter().enumerate() {
                    let state = if block == 306 {
                        3
                    } else if matches!(block, 308 | 181 | 315) {
                        1
                    } else {
                        0
                    };
                    entries.push((block, 1, state));
                    entries.push((block, if layout == 1 { 5 } else { 0 }, state));
                    entries.push((block, 2, state));
                    if i == 0 {
                        entries.push((block, 1, state));
                    }
                }
            }
            3 => entries.extend([
                (308, 1, 2),
                (306, 5, 2),
                (345, 5, 0),
                (315, 0, 1),
                (306, 0, 3),
            ]),
            _ => entries.extend([
                (308, 1, 2),
                (308, 1, 1),
                (308, 0, 0),
                (306, 1, 3),
                (306, 5, 2),
                (345, 2, 0),
                (315, 5, 1),
            ]),
        }
        data.write_b(entries.len() as u8).unwrap();
        for (i, (block, team, state)) in entries.into_iter().enumerate() {
            let x = 3 + (i as i32 % 6) * 6;
            let y = 3 + (i as i32 / 6) * 6;
            let pos = (x << 16) | y;
            set_network_block(&w, pos, block, team);
            let mut t = w.tiles.get_mut(&pos).unwrap();
            match state {
                0 => t.enabled = false,
                1 => t.inventory = vec![(0, 1)],
                2 => {}
                _ => t.power_stored = block_stats(block).power_capacity * 0.5,
            }
            data.write_i(pos).unwrap();
            data.write_s(block).unwrap();
            data.write_b(team).unwrap();
            data.write_b(state).unwrap();
        }
        for capture in [false, true] {
            for kind in 0..4 {
                let queried = if kind == 2 { 5 } else { 2 };
                let enabled = kind != 0;
                let waves = kind != 3;
                {
                    let mut r = w.wave_rules.write();
                    r.wave_team = 2;
                    r.random_wave_ai = enabled;
                    r.waves_enabled = waves;
                    r.core_capture = capture;
                }
                let lanes = Lanes::new(&w);
                for wave in 1..=64 {
                    w.game_state.wave.store(wave, Ordering::Relaxed);
                    // Alternate the first instant in the interval and
                    // its last microtick. Both round to an exact boundary
                    // in f32. Give the Arc clock a different time origin.
                    let elapsed =
                        f64::from(wave - 1) * 5400. + if wave % 2 == 0 { 5399.999999 } else { 0. };
                    w.game_state
                        .simulation_time
                        .restore(crate::state::clock::ClockValue {
                            tick: elapsed,
                            timers: 3. * f64::from(wave),
                        });
                    let mut goals = lanes.goals(&w, queried, NavigationClass::Ground);
                    goals.sort_unstable();
                    data.write_b(goals.len() as u8).unwrap();
                    for &g in &goals {
                        data.write_i(g as i32).unwrap();
                    }
                    totals[0] += 1;
                    totals[1] += goals.len();
                    totals[2] += usize::from(goals.len() > 2 + usize::from(capture));
                }
            }
        }
    }
    assert_eq!(totals, [2560, 8068, 915]);
    if let Some(dir) = std::env::var_os("OXIDE_WAVE_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("wave-fields.bin"), data).unwrap();
    }
}
