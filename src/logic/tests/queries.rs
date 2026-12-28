use super::*;
use crate::network::{
    codec::Writes,
    outbound::NOOP,
    world::{ControlledUnit, DynamicTile, DynamicWorld, PlayerCombatState, UnitAuthority},
};

fn layout(world: &DynamicWorld, data: &mut Vec<u8>) {
    for i in 0i32..64 {
        let cell = (i * 29) % 64;
        let position = ((2 + 4 * (cell % 8)) << 16) | (2 + 4 * (cell / 8));
        let block = match i % 5 {
            0 | 2 => 216,
            1 => 217,
            3 => 218,
            _ => 220,
        };
        let team = [1, 2, 3, 1, 2, 1, 2, 1][(i % 8) as usize];
        data.write_i(position).unwrap();
        data.write_s(block).unwrap();
        data.write_b(team).unwrap();
        world.tiles.insert(
            position,
            DynamicTile {
                position,
                block,
                team,
                health: 100.,
                generation: i as u64 + 1,
                ..Default::default()
            },
        );
    }
    for i in 0..100 {
        let id = 600 + (i * 43) % 100;
        let team = [1, 3, 2, 0, 5, 2, 1, 1, 3, 1][(i % 10) as usize];
        let kind = [0, 1, 3, 7, 12, 16, 20, 25][(i % 8) as usize];
        ubind_insert_unit(world, id, team, kind, 0.);
        world.register_unit_group(id);
        data.write_i(id).unwrap();
        data.write_s(kind).unwrap();
        data.write_b(team).unwrap();
    }
}

fn result(out: &mut Vec<u8>, value: &LObject) {
    let (tag, id) = match value {
        LObject::Null => (0, -1),
        LObject::Unit(id) => (1, *id),
        LObject::Building(pos) => (2, *pos),
        _ => panic!("bad query value {value:?}"),
    };
    out.write_b(tag).unwrap();
    out.write_i(id).unwrap();
}

fn run(view: &WorldView, code: &str) -> ExecutorState {
    let program = compile(code).unwrap();
    let count = program.instructions.len();
    let mut state = ExecutorState::new(program, vec![]);
    state.privileged = true;
    state.run_tick(Some(view), count);
    state
}

fn var<'a>(state: &'a ExecutorState, key: &str) -> &'a LVar {
    &state.vars[state.program.var_index(key).unwrap()]
}

#[test]
fn processor_region_queries_match_tree_order_team_filters_and_aliases() {
    let world = logic_test_world("query");
    let view = WorldView {
        world: &world,
        processor_pos: 0,
        out: &NOOP,
    };
    let mut data = vec![];
    layout(&world, &mut data);
    let mut requests = 0;
    let mut hits = 0;
    for pass in 0..3 {
        for i in 0..100 {
            let id = 600 + (i * 43) % 100;
            let mut unit = world.enemies.get_mut(&id).unwrap();
            unit.x = ((i * 13 + 9 * pass) % 33 * 8) as f32;
            unit.y = ((i * 29 + 7 * pass) % 31 * 8) as f32;
            data.write_f(unit.x).unwrap();
            data.write_f(unit.y).unwrap();
        }
        for shape in ["rect", "circle"] {
            for kind in ["unit", "building", "bullet"] {
                for team in ["null", "@sharded", "@crux", "3", "5", "0", "@green", "256"] {
                    for bounds in [
                        "0 0 32 32",
                        "16 16 8 6",
                        "10.5 2.75 4.5 9.25",
                        "0 8 0 5",
                        "16 16 32 32",
                        "16 16 -1 8",
                        "30 20 8 10",
                    ] {
                        let code=format!("query rect unit null 0 0 1 1\nset alias @queries\nquery {shape} {kind} {team} {bounds}\nsensor count @queries @size\nsensor length alias @bufferSize\nread head alias 0\nread missing @queries count\nread negative @queries -1");
                        let state = run(&view, &code);
                        let LObject::Query(seq) = &var(&state, "@queries").objval else {
                            panic!("no sequence for {code}")
                        };
                        assert_eq!(var(&state, "count").num(), seq.len() as f64);
                        assert_eq!(var(&state, "length").num(), seq.len() as f64);
                        assert_eq!(var(&state, "head").objval, seq.at(0));
                        for name in ["negative", "missing"] {
                            assert!(
                                var(&state, name).isobj
                                    && var(&state, name).objval == LObject::Null
                            );
                        }
                        if kind == "bullet" {
                            assert_eq!(seq.len(), 0);
                        }
                        data.write_utf(&code).unwrap();
                        data.write_s(seq.len() as i16).unwrap();
                        for index in 0..seq.len() {
                            result(&mut data, &seq.at(index as i32));
                        }
                        requests += 1;
                        hits += seq.len();
                    }
                }
            }
        }
    }
    assert_eq!(requests, 1008);
    assert_eq!(hits, 5502);
    let mut limited = ExecutorState::new(
        compile("query rect unit null 0 0 32 32\nread first @queries 0").unwrap(),
        vec![],
    );
    limited.run_tick(Some(&view), 2);
    assert_eq!(var(&limited, "first").objval, LObject::Null);
    assert_eq!(var(&limited, "@queries").objval, LObject::Null);
    if let Some(dir) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(dir).join("region-query.bin"), data).unwrap();
    }
}

#[test]
fn fetch_uses_insertion_order_and_only_typed_filters() {
    let world = logic_test_world("fetch");
    let view = WorldView {
        world: &world,
        processor_pos: 0,
        out: &NOOP,
    };
    let mut data = vec![];
    layout(&world, &mut data);
    let mut count = 0;
    for kind in ["unit", "build", "player", "core"] {
        for team in ["@sharded", "@crux", "0", "3", "4", "5"] {
            for extra in ["null", "@dagger", "@copper-wall", "\"dagger\"", "@lead"] {
                for i in [-1, 0, 1, 3, 11, 100] {
                    let code = format!(
                        "fetch {kind} out {team} {i} {extra}\nfetch {kind}Count n {team} 0 {extra}"
                    );
                    let state = run(&view, &code);
                    assert!(var(&state, "out").isobj, "{code}");
                    assert!(!var(&state, "n").isobj);
                    data.write_utf(&code).unwrap();
                    result(&mut data, &var(&state, "out").objval);
                    data.write_i(var(&state, "n").num() as i32).unwrap();
                    count += 1;
                }
            }
        }
    }
    assert_eq!(count, 720);
    if let Some(dir) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(dir).join("team-fetch.bin"), data).unwrap();
    }
}

#[test]
fn player_fetch_follows_possession_without_duplicating_the_core_avatar() {
    let world = logic_test_world("pilot-fetch");
    let view = WorldView {
        world: &world,
        processor_pos: 0,
        out: &NOOP,
    };
    let id = 2_000_001;
    let mut session = crate::network::world::SessionPlayer {
        id: 1,
        unit_id: id,
        controlled_unit: ControlledUnit::Core,
        uuid: "user".into(),
        name: "user".into(),
        color: 0,
        last_snapshot: -1,
        viewport: [0.; 4],
        x: 80.,
        y: 80.,
        mouse_x: 0.,
        mouse_y: 0.,
        rotation: 0.,
        velocity_x: 0.,
        velocity_y: 0.,
        boosting: false,
        shooting: false,
        building: true,
        last_command: None,
        docked_type: None,
        active_plans: Default::default(),
        mining_position: None,
        mining_progress: 0.,
        carried_item: -1,
        carried_amount: 0,
        preview_plan_group: -1,
        preview_plans: vec![],
        selection: Default::default(),
        weapon_aim: None,
        admin: false,
        chat_rate: Default::default(),
    };
    world.players.insert(
        id,
        PlayerCombatState {
            uuid: session.uuid.clone(),
            player_id: 1,
            unit_id: id,
            x: 80.,
            y: 80.,
            health: 150.,
            shield: 0.,
            status_effect: -1,
            status_duration: 0.,
            statuses: vec![],
            dead: false,
            respawn_timer: 0.,
            team: 1,
            payloads: vec![],
            core_kind: Some(35),
            flag: 0.,
        },
    );
    ubind_insert_unit(&world, 9, 1, 0, 0.);
    world.enemies.get_mut(&9).unwrap().authority = UnitAuthority::Player { player_id: 1 };
    for (control, expect, total) in [
        (ControlledUnit::Core, LObject::Unit(id), 2.),
        (ControlledUnit::Standard(9), LObject::Unit(9), 1.),
        (ControlledUnit::Building(1234), LObject::Building(1234), 1.),
    ] {
        session.controlled_unit = control;
        world.player_sessions.insert(id, session.clone());
        let state=run(&view,"fetch player actor @sharded 0 null\nfetch unitCount n @sharded 0 null\nfetch unitCount alphas @sharded 0 @alpha\nquery rect unit @sharded -5 -5 42 42\nsensor hits @queries @size");
        assert_eq!(var(&state, "actor").objval, expect);
        assert_eq!(var_num(&state, "n"), total);
        assert_eq!(var_num(&state, "alphas"), total - 1.);
        assert_eq!(var_num(&state, "hits"), total);
    }
}

#[test]
fn query_accepts_default_bounds_and_rejects_fetch_syntax() {
    let (program, diagnostics) = compile_report("query\nquery unitCount result @sharded @dagger");
    let program = program.unwrap();
    assert!(matches!(program.instructions[0], Instr::Query(_)));
    assert!(matches!(program.instructions[1], Instr::NoOp));
    assert_eq!(diagnostics.len(), 1);
    assert!(diagnostics[0].contains("query"));
}
