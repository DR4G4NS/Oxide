use super::*;
use crate::network::{buildings::construction::block_footprint, world::DynamicTile};
use std::fmt::Write;

fn output(state: &ExecutorState, name: &str) -> String {
    let Some(i) = state.program.var_index(name) else {
        return "-".into();
    };
    let v = &state.vars[i];
    if !v.isobj {
        return format!("{}", v.numval);
    }
    match v.objval {
        LObject::Null => "null".into(),
        LObject::Building(pos) => format!("b{pos}"),
        LObject::Block(id) => format!("t{id}"),
        _ => panic!("unexpected result {v:?}"),
    }
}

#[test]
fn logic_locations_and_tile_layers_match_bound_units_teams_and_visibility() {
    let mut world = logic_test_world("spatial");
    world.floors.fill(33);
    let mut data = String::new();
    for (x, y, overlay) in [
        (1, 2, 1),
        (29, 28, 1),
        (3, 13, 167),
        (29, 24, 167),
        (12, 16, 168),
        (15, 20, 170),
    ] {
        if overlay == 1 {
            world.enemy_spawns.write().push((x as i16, y as i16));
        }
        world.overlays[y * 32 + x] = overlay;
        writeln!(data, "overlay {x} {y} {overlay}").unwrap();
    }
    for (x, y, block, team, damaged) in [
        (4, 4, 339, 1, false),
        (27, 27, 339, 2, false),
        (9, 9, 345, 1, false),
        (17, 8, 345, 2, false),
        (3, 25, 349, 1, false),
        (25, 5, 349, 1, true),
        (7, 25, 349, 2, false),
        (24, 25, 349, 2, false),
        (17, 25, 306, 1, false),
        (6, 13, 315, 1, false),
        (12, 4, 181, 1, true),
        (5, 21, 325, 1, false),
        (24, 18, 249, 1, false),
        (17, 14, 384, 1, false),
        (26, 12, 306, 2, false),
        (15, 3, 432, 1, false),
        (7, 18, 353, 1, false),
        (15, 29, 426, 2, false),
        (21, 9, 282, 1, false),
        (22, 3, 393, 2, false),
        (8, 28, 245, 1, false),
    ] {
        let pos = (x << 16) | y;
        let health = crate::game::content::block_health(block) - if damaged { 3.0 } else { 0.0 };
        world.tiles.insert(
            pos,
            DynamicTile {
                position: pos,
                team,
                block,
                health,
                occupied: block_footprint(&world, pos, block).unwrap(),
                ..Default::default()
            },
        );
        writeln!(data, "build {x} {y} {block} {team} {health}").unwrap();
    }
    let pos = (15 << 16) | 3;
    let view = WorldView {
        world: &world,
        processor_pos: pos,
        out: &crate::network::outbound::NOOP,
    };
    let mut cases = 0;
    for kind in [0, 9, 20, 48] {
        for (x, y) in [(0.0, 0.0), (3.0, 25.0), (16.5, 14.0), (29.0, 28.0)] {
            let id = 100 + cases;
            ubind_insert_unit(&world, id, 1, kind, 0.0);
            {
                let mut unit = world.enemies.get_mut(&id).unwrap();
                unit.x = x * 8.0;
                unit.y = y * 8.0;
            }
            writeln!(data, "unit {kind} {x} {y}").unwrap();
            let mut run = |instruction: &str| {
                let program = crate::logic::compiler::compile_for(
                    instruction,
                    false,
                    false,
                    crate::compat_target::SimulationVersion::Current,
                )
                .0
                .unwrap();
                let mut state = ExecutorState::new(program, vec![]);
                state.bound_unit = Some(id);
                state.run_tick(Some(&view), 1);
                let logic = matches!(
                    world.enemies.get(&id).unwrap().authority,
                    UnitAuthority::Logic { .. }
                );
                writeln!(
                    data,
                    "{instruction}\t{} {} {} {} {} {} {logic}",
                    output(&state, "x"),
                    output(&state, "y"),
                    output(&state, "found"),
                    output(&state, "building"),
                    output(&state, "kind"),
                    output(&state, "floor")
                )
                .unwrap();
                cases += 1;
                state
            };
            for (qx, qy, r) in [
                (x, y, 0.0),
                (x + 3.0, y + 4.0, 5.0),
                (x + 3.0, y + 4.0, 5.01),
            ] {
                run(&format!("ucontrol within {qx} {qy} {r} found 0"));
            }
            assert!(!matches!(
                world.enemies.get(&id).unwrap().authority,
                UnitAuthority::Logic { .. }
            ));
            for (qx, qy) in [
                (-0.51, 2.0),
                (-0.25, 1.0),
                (1.0, 2.0),
                (3.0, 13.0),
                (5.0, 5.0),
                (11.49, 4.0),
                (11.5, 4.0),
                (9.0, 10.0),
                (17.0, 8.0),
                (26.0, 27.0),
                (27.5, 0.0),
                (27.49, 0.0),
                (31.2, 31.0),
                (31.5, 31.0),
                (32.0, 3.0),
            ] {
                run(&format!("ucontrol getBlock {qx} {qy} kind building floor"));
            }
            for group in [
                "core",
                "storage",
                "turret",
                "generator",
                "factory",
                "repair",
                "battery",
                "reactor",
                "drill",
                "shield",
                "extinguisher",
                "launchPad",
                "unitCargoUnloadPoint",
                "unitAssembler",
                "hasFogRadius",
                "steamVent",
                "blockRepair",
                "synced",
            ] {
                for enemy in [0, 1] {
                    run(&format!(
                        "ulocate building {group} {enemy} @copper x y found building"
                    ));
                }
            }
            for item in ["copper", "lead", "coal", "titanium"] {
                run(&format!("ulocate ore core true @{item} x y found building"));
            }
            run("ulocate spawn core true @copper x y found building");
            run("ulocate damaged core true @copper x y found building");
            run("ucontrol unbind 0 0 0 0 0");
        }
    }
    assert_eq!(cases, 976);
    if let Some(path) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
        std::fs::write(std::path::Path::new(&path).join("logic-locate.txt"), data).unwrap();
    }
}

#[test]
fn within_and_unbind_preserve_nonlogic_plans_and_disabled_rules_skip_instructions() {
    let (world, pos) = ucontrol_world();
    insert_logic_unit(&world, UNIT, Some((0, 55.0, 53.0)));
    world.enemies.get_mut(&UNIT).unwrap().authority = UnitAuthority::Command;
    let state = run_bound_instruction(&world, pos, "ucontrol within 10 10 0.1 inside", UNIT);
    assert_eq!(var_num(&state, "inside"), 1.0);
    assert_eq!(authority_of(&world, UNIT), UnitAuthority::Command);
    assert_eq!(world.unit_orders.get(&UNIT).unwrap().target_x, Some(55.0));
    world.enemies.get_mut(&UNIT).unwrap().authority = UnitAuthority::DefaultAi;
    world.enemies.get_mut(&UNIT).unwrap().mine_progress = 12.0;
    run_bound_instruction(&world, pos, "ucontrol unbind", UNIT);
    assert_eq!(world.enemies.get(&UNIT).unwrap().mine_progress, 12.0);
    world.wave_rules.write().logic_unit_control = false;
    run_bound_instruction(&world, pos, "ucontrol flag 41", UNIT);
    assert_eq!(world.enemies.get(&UNIT).unwrap().flag, 0.0);
    assert_eq!(authority_of(&world, UNIT), UnitAuthority::DefaultAi);
}
