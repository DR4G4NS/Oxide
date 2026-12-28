use super::*;
use crate::network::{
    codec::Writes,
    combat::kill_enemy,
    outbound::NOOP,
    simulation::teams::assignment,
    units::{respawn, test_session},
};

#[test]
fn team_lists_change_between_frames_and_preserve_falls_and_pilot_slots() {
    let (world, pos) = ubind_world(1);
    let mut script = Vec::new();
    for team in ["@sharded", "@crux"] {
        for (kind, filter) in [
            ("unit", "null"),
            ("unit", "@alpha"),
            ("unit", "@dagger"),
            ("unit", "@poly"),
            ("player", "null"),
        ] {
            script.push(format!("fetch {kind}Count count {team} 0 {filter}"));
            for index in -1..12 {
                script.push(format!("fetch {kind} got {team} {index} {filter}"));
                script.push("ubind got".to_owned());
            }
        }
    }
    for _ in 0..4 {
        for unit in ["@alpha", "@dagger", "@poly"] {
            script.push(format!("ubind {unit}"));
        }
    }
    let source = script.join("\n");
    let program = compile_for(&source, true, false, world.game_state.simulation_version)
        .0
        .unwrap();
    world
        .logic_executors
        .insert(pos, ExecutorState::new(program.clone(), vec![]));
    let view = WorldView {
        world: &world,
        processor_pos: pos,
        out: &NOOP,
    };
    let mut state = ExecutorState::new(program, vec![]);
    state.privileged = true;
    let mut data = vec![];
    data.write_utf(&source).unwrap();
    let mut ticks = 0;
    let mut checks = 0;
    let mut falling = 0;
    let scenarios: &[&[(u8, i32, i16, u8)]] = &[
        &[
            (1, 101, 0, 1),
            (2, 901, 57, 1),
            (1, 201, 21, 1),
            (2, 902, 17, 1),
            (1, 102, 0, 1),
            (2, 903, 40, 1),
            (1, 103, 0, 2),
            (2, 904, 7, 2),
        ],
        &[(3, 101, 0, 0), (1, 104, 0, 1)],
        &[(4, 201, 0, 0), (2, 905, 5, 1)],
        &[(5, 902, 17, 1), (1, 202, 21, 2)],
        &[(2, 906, 13, 1), (3, 103, 0, 0)],
        &[(1, 105, 0, 1), (1, 106, 0, 1), (5, 901, 57, 1)],
        &[(4, 202, 0, 0), (1, 203, 21, 1)],
        &[(5, 904, 7, 2), (3, 106, 0, 0)],
        &[(3, 104, 0, 0), (3, 102, 0, 0)],
        &[],
    ];
    for ops in scenarios {
        for before in [true, false] {
            if !before {
                crate::logic::roster::begin(&world);
            }
            data.write_bool(before).unwrap();
            data.write_b(if before { 0 } else { ops.len() as u8 })
                .unwrap();
            if !before {
                for &(action, id, kind, team) in *ops {
                    data.write_b(action).unwrap();
                    data.write_i(id).unwrap();
                    data.write_s(kind).unwrap();
                    data.write_b(team).unwrap();
                    match action {
                        1 => ubind_insert_unit(&world, id, team, kind, 0.),
                        2 => {
                            let mut actor = test_session(i32::from(kind));
                            actor.unit_id = id;
                            let mut body = respawn::fresh_profile(
                                &world,
                                team,
                                actor.id,
                                id,
                                actor.uuid.clone(),
                            );
                            body.dead = false;
                            body.health = 100.;
                            body.core_kind = Some(35);
                            world.players.insert(id, body);
                            assignment::confirmed(&world, actor.id);
                            world.player_sessions.insert(id, actor);
                            world.register_unit_group(id);
                        }
                        3 => ubind_remove_unit(&world, id),
                        4 => {
                            world.enemies.get_mut(&id).unwrap().elevation = 1.;
                            kill_enemy(&world, &NOOP, id);
                            assert!(!world.enemies.contains_key(&id));
                            assert!(world
                                .game_state
                                .extras
                                .destruction
                                .lock()
                                .visible_falls()
                                .any(|w| w.unit.id == id));
                        }
                        5 => {
                            assignment::disconnected(&world, i32::from(kind));
                            world.player_sessions.remove(&id);
                            world.players.remove(&id);
                            world.release_unit_slot(id);
                        }
                        _ => unreachable!(),
                    }
                }
            }
            if before {
                crate::logic::roster::begin(&world);
            }
            for _ in &script {
                state.run_tick(Some(&view), 1);
                let got = &state.vars[state.program.var_index("got").unwrap()];
                let selected = state.bound_unit.unwrap_or(-1);
                if selected == 201 && !world.enemies.contains_key(&201) {
                    falling += 1;
                }
                data.write_i(var_num(&state, "count") as i32).unwrap();
                data.write_i(match got.objval {
                    LObject::Unit(id) => id,
                    _ => -1,
                })
                .unwrap();
                data.write_i(selected).unwrap();
                checks += 1;
            }
            crate::logic::roster::end(&world);
            ticks += 1;
        }
    }
    assert_eq!((ticks, checks), (20, 5640));
    assert!(falling > 20);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("logic-roster.bin"), data).unwrap();
    }
}
