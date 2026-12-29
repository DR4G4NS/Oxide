//! Logic.update latches the game-over gate, runs team rules and then
//! checks objectives. The outcome sees the final topology and wave.
use super::*;
use crate::{
    game::{
        resources::try_item_id_from_name,
        unit_types::{core_block_unit_type, unit_name_from_id},
    },
    network::{
        economy::team_unit_count,
        outbound::capture::CapturedPackets,
        protocol::{COMPLETE_OBJECTIVE_PACKET_ID, UPDATE_GAME_OVER_PACKET_ID},
        simulation::frame,
    },
};
use std::sync::atomic::Ordering;

#[test]
fn objective_scripts_see_filled_cores_and_prebuild_before_the_round_check() {
    let mut data = Vec::new();
    let mut totals = [0usize; 4];
    for team in [1u8, 4] {
        for core in 339..=344 {
            let kind = core_block_unit_type(core).unwrap();
            let unit = unit_name_from_id(kind).unwrap();
            let (planet, item) = if core < 342 {
                ("serpulo", "copper")
            } else {
                ("erekir", "beryllium")
            };
            let item_id = try_item_id_from_name(item).unwrap() as usize;
            for mode in 0..4u8 {
                for start in [false, true] {
                    let mut w = authority_world();
                    w.floors.fill(33);
                    w.core_position = -1;
                    let script = format!("setrule canGameOver {} 0 0 100 100", u8::from(!start));
                    let rules=serde_json::json!({
                        "planet":planet,"defaultTeam":team,"waveTeam":2,
                        "canGameOver":start,"waves":true,"waveTimer":true,
                        "winWave":3,"unitCap":100,"coreIncinerates":false,
                        "objectives":[
                            {"class":"Item","item":item,"amount":1,"parents":[]},
                            {"class":"UnitCount","unit":unit,"count":1,"parents":[]},
                            {"class":"Timer","duration":1,"parents":[0,1]},
                            {"class":"Timer","duration":1,"parents":[],"completionLogicCode":script},
                        ]
                    }).to_string();
                    {
                        let mut r = w.wave_rules.write();
                        *r = parse_wave_rules(&rules);
                        assert_eq!(r.objectives.len(), 4);
                        r.team_rules.insert(
                            team,
                            TeamRule {
                                fill_items: mode & 1 != 0,
                                prebuild_ai: mode & 2 != 0,
                                ..Default::default()
                            },
                        );
                    }
                    place(&w, WEST, core, team);
                    *items_for_team_mut(&w, team) = vec![0; 22];
                    w.game_state.wave.store(3, Ordering::Relaxed);
                    *w.game_state.wave_time.write() = 900.;
                    data.write_typeio_string(Some(&rules)).unwrap();
                    data.write_b(mode).unwrap();
                    data.write_s(core).unwrap();
                    data.write_s(kind).unwrap();
                    data.write_s(item_id as i16).unwrap();
                    for t in 1..=3 {
                        *w.game_state.simulation_time.write() = t as f32;
                        let out = CapturedPackets::default();
                        frame::update(&w, &out, 1.);
                        let rules = w.wave_rules.read();
                        let flags = rules
                            .objectives
                            .iter()
                            .enumerate()
                            .fold(0u8, |m, (i, o)| m | (u8::from(o.complete) << i));
                        let over = w.game_state.game_over.load(Ordering::Relaxed);
                        data.write_i(items_for_team(&w, team)[item_id]).unwrap();
                        data.write_i(team_unit_count(&w, team, kind) as i32)
                            .unwrap();
                        data.write_b(flags).unwrap();
                        data.write_bool(rules.can_game_over).unwrap();
                        data.write_bool(over).unwrap();
                        let seq = out
                            .0
                            .lock()
                            .iter()
                            .filter_map(|b| match b[0] {
                                UNIT_SPAWN_PACKET_ID => Some(100),
                                COMPLETE_OBJECTIVE_PACKET_ID => b.last().copied(),
                                UPDATE_GAME_OVER_PACKET_ID => Some(101),
                                _ => None,
                            })
                            .collect::<Vec<u8>>();
                        data.write_b(seq.len() as u8).unwrap();
                        data.extend_from_slice(&seq);
                        totals[0] += usize::from(t == 1) * flags.count_ones() as usize;
                        totals[1] += usize::from(t == 1 && over);
                        totals[2] += usize::from(t == 2 && over);
                        totals[3] += seq.len();
                    }
                }
            }
        }
    }
    assert_eq!(totals, [216, 48, 96, 360]);
    if let Some(dir) = std::env::var_os("OXIDE_CORE_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("objective-turns.bin"), data).unwrap();
    }
}
