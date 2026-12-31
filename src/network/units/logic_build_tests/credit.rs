//! A unit's whole and fractional construction time survives a controller
//! handoff. Compare processor orders against the physical unit each tick.
use super::*;
use crate::{
    network::{
        buildings::construction::{apply_build_plans, player_turn},
        decoders::apply_set_unit_command_for_team,
        units::{authority_tests::session, switch_player_unit},
        world::{ControlledUnit, UnitAuthority, UnitBuildPlan},
    },
    state::administration::Administration,
};
use std::sync::Arc;

const SITE: i32 = (72 << 16) | 59;
const DELTAS: [f32; 6] = [0.25, 0.5, 1.5, 0.875, 2., 0.5];
const KINDS: [i16; 19] = [
    5, 6, 7, 8, 21, 22, 23, 24, 30, 31, 32, 33, 34, 35, 36, 37, 58, 59, 60,
];

fn trial(admin: &Administration, kind: i16, team: u8, mode: u8, data: &mut Vec<u8>) {
    let mut world = builder_world();
    if (30..=34).contains(&kind) && !matches!(mode, 14 | 15) {
        for y in 46..=66 {
            world.floors[y * 144 + 51..=y * 144 + 68].fill(22);
        }
    }
    let w = Arc::new(world);
    let mut pilot = session(17);
    pilot.x = 480.;
    pilot.y = 445.;
    let events = Frames::default();
    {
        let mut rules = w.wave_rules.write();
        rules.waves_enabled = false;
        rules.attack_mode = team == 2;
        rules.enemy_core_build_radius = 0.;
        rules.logic_unit_control = true;
        rules.logic_unit_build = true;
        rules.logic_unit_deconstruct = true;
    }
    place(&w, CORE, 339, team);
    place(&w, PROCESSOR, 432, team);
    let remove = matches!(mode, 3 | 5);
    let order = if remove {
        place(&w, SITE, 217, team);
        "ucontrol deconstruct 72 59"
    } else {
        "ucontrol build 72.49 59.5 @copper-wall-large -1 0"
    };
    *items_for_team_mut(&w, team) = vec![500; 22];
    let id = spawn_unit_world(&w, kind, team, 480., 445., 137.).unwrap();
    // A pre-existing queue is independent of the command. Sending the
    // same repair command again, however, explicitly clears this queue.
    if matches!(mode, 12 | 13) {
        assert!(apply_set_unit_command_for_team(&w, team, &[id], 1));
        w.enemies
            .get_mut(&id)
            .unwrap()
            .build_plans
            .push(UnitBuildPlan {
                position: SITE,
                block: 217,
                config: vec![0],
                ..Default::default()
            });
        if mode == 13 {
            apply_set_unit_command_for_team(&w, team, &[id], 1);
        }
    }
    data.write_s(kind).unwrap();
    data.write_b(team).unwrap();
    data.write_b(mode).unwrap();
    data.write_i(id).unwrap();
    for tick in 1..=36 {
        let dt = DELTAS[(tick - 1) % DELTAS.len()];
        if tick == 1 && matches!(mode, 1 | 4 | 5 | 7 | 15) {
            execute(&w, &events, kind, "ucontrol stop", false);
        }
        if matches!((mode, tick), (1, 16) | (2 | 3, 11) | (4, 4)) {
            execute(&w, &events, kind, "ucontrol unbind", false);
        }
        if matches!((mode, tick), (6 | 7, 17) | (8..=11 | 16 | 17, 1)) {
            switch_player_unit(&w, &mut pilot, Some(id));
            w.player_sessions.insert(pilot.unit_id, pilot.clone());
            let wall = UnitBuildPlan {
                position: SITE,
                block: 217,
                config: vec![0],
                ..Default::default()
            };
            let queue = if matches!(mode, 8 | 10) {
                &[][..]
            } else {
                std::slice::from_ref(&wall)
            };
            apply_build_plans(
                &mut pilot,
                queue,
                &w,
                &events,
                admin,
                !matches!(mode, 9 | 17),
            )
            .unwrap();
        }
        if tick == 7 && matches!(mode, 16 | 17) {
            let (_, mut departed) = w.player_sessions.remove(&pilot.unit_id).unwrap();
            crate::network::units::release_player_control(&w, &mut departed);
            assert!(!w.player_sessions.contains_key(&pilot.unit_id));
            assert!(!w.strategy.player_plans.contains_key(&pilot.unit_id));
        }
        if matches!((mode, tick), (8, 17) | (9..=11, 7)) {
            switch_player_unit(&w, &mut pilot, None);
            w.player_sessions.remove(&pilot.unit_id);
            if mode == 9 {
                apply_set_unit_command_for_team(&w, team, &[id], 2);
            }
        }
        if matches!(
            (mode, tick),
            (2 | 3, 1) | (4, 4) | (0..=3 | 5 | 8 | 10 | 11, 17)
        ) {
            execute(&w, &events, kind, order, false);
        }
        *w.game_state.simulation_time.write() += dt;
        collision::sample_motion(&w, dt);
        let possessed = w
            .player_sessions
            .get(&pilot.unit_id)
            .is_some_and(|p| p.controlled_unit == ControlledUnit::Standard(id));
        crate::network::simulation::waves::live(&w, &events, dt);
        if matches!(mode, 14 | 15) {
            assert!(!w.enemies.contains_key(&id));
            assert!(!w.game_state.extras.logic_controls.contains_key(&id));
            assert!(!w.game_state.extras.builders.contains_key(&id));
            assert!(!w.tiles.contains_key(&SITE));
            return;
        }
        let unit = w.enemies.get(&id).unwrap().clone();
        assert!(unit.health > 0., "kind {kind} mode {mode} turn {tick}");
        let logic = matches!(unit.authority, UnitAuthority::Logic { .. });
        let extras = &w.game_state.extras;
        let credit = if possessed {
            w.strategy.player_plans.get(&pilot.unit_id).unwrap().credit
        } else if logic {
            extras
                .logic_controls
                .get(&id)
                .map_or(0., |v| v.build_credit)
        } else {
            extras.builders.get(&id).map_or(0., |v| v.credit)
        };
        let (block, progress) = w.tiles.get(&SITE).map_or((0, 0.), |t| {
            (
                t.block,
                if is_construct_block(t.block) {
                    t.production_progress
                } else {
                    0.
                },
            )
        });
        if matches!(mode, 16 | 17) && tick == 7 {
            assert!(!matches!(unit.authority, UnitAuthority::Player { .. }));
            if matches!(kind, 58..=60) {
                assert_eq!(unit.build_plans[0].position, SITE);
                assert!(unit.update_building);
            } else {
                assert!(unit.build_plans.is_empty());
            }
        }
        if mode == 12 && tick == 3 {
            assert!(progress > 0.);
        } else if mode == 13 {
            assert!(unit.build_plans.is_empty());
            assert_eq!(block, 0);
        }
        data.write_bool(logic).unwrap();
        data.write_bool(unit.update_building).unwrap();
        data.write_i(unit.build_plans.first().map_or(-1, |p| p.position))
            .unwrap();
        data.write_f(credit).unwrap();
        data.write_s(block).unwrap();
        data.write_f(progress).unwrap();
        data.write_i(items_for_team(&w, team)[0]).unwrap();
    }
}

#[test]
fn builder_time_carries_across_processor_control_and_unbind() {
    let admin = Administration::with_file(
        std::env::temp_dir().join(format!("oxide-credit-{}.json", std::process::id())),
    );
    let mut data = Vec::new();
    for kind in KINDS {
        for team in 1..=2 {
            let modes = if team == 1 { 12 } else { 6 };
            for mode in 0..modes {
                trial(&admin, kind, team, mode, &mut data);
            }
        }
    }
    for kind in KINDS {
        for mode in 16..=17 {
            trial(&admin, kind, 1, mode, &mut data);
        }
    }
    for mode in 12..=13 {
        trial(&admin, 21, 1, mode, &mut data);
    }
    // A stranded ship dies on the first turn, even when a processor
    // took control immediately before that turn.
    for kind in 30..=34 {
        for team in 1..=2 {
            for mode in 14..=15 {
                trial(&admin, kind, team, mode, &mut data);
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDER_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("build-credit.bin"), data).unwrap();
    }
}

#[test]
fn switching_workers_keeps_each_build_counter_on_its_original_unit() {
    let admin = Administration::with_file(
        std::env::temp_dir().join(format!("oxide-clocks-{}.json", std::process::id())),
    );
    let w = Arc::new(builder_world());
    let events = Frames::default();
    place(&w, CORE, 339, 1);
    let mut pilot = session(21);
    let first = spawn_unit_world(&w, 21, 1, 480., 470., 90.).unwrap();
    let second = spawn_unit_world(&w, 22, 1, 500., 485., 90.).unwrap();
    let clocks = &w.game_state.extras.builders;
    clocks.entry(first).or_default().credit = 6.25;
    clocks.entry(second).or_default().credit = 2.5;

    for (id, previous) in [(first, 6.25), (second, 2.5), (first, 6.75), (second, 3.)] {
        switch_player_unit(&w, &mut pilot, Some(id));
        w.player_sessions.insert(pilot.unit_id, pilot.clone());
        apply_build_plans(&mut pilot, &[], &w, &events, &admin, true).unwrap();
        assert_eq!(
            w.strategy.player_plans.get(&pilot.unit_id).unwrap().credit,
            previous
        );
        player_turn(&w, &events, &pilot, 0.5);
        assert_eq!(clocks.get(&id).unwrap().credit, previous + 0.5);
    }
    switch_player_unit(&w, &mut pilot, None);
    assert_eq!(clocks.get(&first).unwrap().credit, 7.25);
    assert_eq!(clocks.get(&second).unwrap().credit, 3.5);
}
