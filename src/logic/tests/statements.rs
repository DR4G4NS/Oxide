use super::*;
use crate::{
    compat_target::SimulationVersion, logic::compiler::compile_for, network::codec::Writes,
};

fn write_case(data: &mut Vec<u8>, v: SimulationVersion, line: &str, world: bool, allow: bool) {
    let source = format!("set head 1\n{line}\nset tail 2");
    let (program, _) = compile_for(&source, world, allow, v);
    let p = program.expect(line);
    let active = match p.instructions.as_slice() {
        [Instr::Set(..), Instr::Set(..)] => 0,
        [Instr::Set(..), Instr::NoOp, Instr::Set(..)] => 1,
        [Instr::Set(..), _, Instr::Set(..)] => 2,
        _ => panic!("unexpected instruction count for {line}"),
    };
    let vars: Vec<_> = p.vars.iter().filter(|v| v.in_executor_pool()).collect();
    data.write_utf(line).unwrap();
    data.write_bool(world).unwrap();
    data.write_bool(allow).unwrap();
    data.write_b(active).unwrap();
    data.write_b(vars.len() as u8).unwrap();
    for var in vars {
        data.write_utf(&var.name).unwrap();
    }
}

fn lookup_outputs(data: &mut Vec<u8>, v: SimulationVersion) {
    // Non-lookable ContentTypes are still valid operands. A lookup
    // overwrites its destination even when no entry exists.
    for row in include_str!("../../game/content_counts.tsv")
        .lines()
        .skip(1)
    {
        let kind = row.split('\t').nth(1).unwrap();
        let source = format!("set result 13; lookup {kind} result index");
        let prog = compile_for(&source, false, false, v).0.unwrap();
        let index = prog.var_index("index").expect(kind);
        let result = prog.var_index("result").unwrap();
        let mut state = ExecutorState::new(prog, vec![]);
        for id in (-2..=448).chain([65536]) {
            state.vars[index].numval = f64::from(id);
            state.vars[index].isobj = false;
            state.run_tick(None, 2);
            let output = &state.vars[result];
            assert!(output.isobj, "{kind} {id}");
            let value = match (&output.objval, kind) {
                (LObject::Null, _) => -1,
                (LObject::Block(n), "block")
                | (LObject::UnitType(n), "unit")
                | (LObject::Item(n), "item")
                | (LObject::Liquid(n), "liquid") => *n,
                (LObject::Team(n), "team") => i16::from(*n),
                (other, _) => panic!("lookup {kind} returned {other:?}"),
            };
            data.write_s(value).unwrap();
        }
    }
}

#[test]
fn registered_instructions_keep_defaults_permissions_and_variable_ids() {
    for v in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let enums: Vec<_> = include_str!("enums.tsv").lines().skip(1).collect();
        data.write_s(enums.len() as i16).unwrap();
        for line in &enums {
            data.write_utf(line).unwrap();
        }
        lookup_outputs(&mut data, v);
        let mut count = 0;
        let mut names = std::collections::BTreeSet::new();
        for row in include_str!("../compiler/statements.tsv")
            .lines()
            .filter(|l| !l.starts_with('#'))
        {
            let (scope, fields) = row.split_once('\t').unwrap();
            assert!(matches!(scope, "world" | "all"));
            let canonical = fields.replace("[empty]", "");
            let tokens: Vec<_> = canonical.split_ascii_whitespace().collect();
            assert!(names.insert(tokens[0].to_owned()));
            data.write_utf(&canonical).unwrap();
            data.write_bool(scope == "world").unwrap();
            let mut variants = Vec::new();
            for n in 1..=tokens.len() {
                variants.push(tokens[..n].join(" "));
            }
            // Distinguish reference fields, syntactically invalid enum
            // values, ignored tails and omitted optional operands.
            for n in 1..tokens.len() {
                let mut changed = tokens.clone();
                changed[n] = "slot";
                if changed[0] != "jump" || n != 1 {
                    variants.push(changed.join(" "));
                }
            }
            if tokens.len() < 14 {
                variants.push(format!("{} extra", canonical.trim_end()));
            }
            for row in &enums {
                let mut fields = row.split('\t');
                if fields.next() != Some(tokens[0]) {
                    continue;
                }
                let i = fields.next().unwrap().parse::<usize>().unwrap();
                for value in fields.next().unwrap().split_ascii_whitespace() {
                    let mut changed = tokens.clone();
                    changed[i] = value;
                    variants.push(changed.join(" "));
                }
            }
            data.write_s((variants.len() * 3) as i16).unwrap();
            for variant in variants {
                for (world, allow) in [(false, false), (true, false), (true, true)] {
                    write_case(&mut data, v, &variant, world, allow);
                    count += 1;
                }
            }
        }
        assert_eq!(names.len(), 53);
        assert_eq!(count, 2610);
        if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
            std::fs::write(
                std::path::PathBuf::from(dir).join(format!("logic-fields-{}.bin", v.name())),
                data,
            )
            .unwrap();
        }
    }
}

#[test]
fn installed_programs_fill_omitted_operands_and_ignore_invalid_enum_fields() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let code = "set result 81; set result; set a 5; set b 4; op add sum; print; printchar; \
                    jump 0 unknown shadow false; ulocate building missing true @copper bx by ok out; \
                    control invalid link 1 0 0 0; radar enemy any invalid distance turret 1 obj; \
                    makemarker unknown key x y replace; set finished 1";
        let prog = compile_for(code, true, false, version).0.unwrap();
        for invalid in ["unknown", "shadow", "bx", "ok", "link", "turret", "obj"] {
            assert!(prog.var_index(invalid).is_none(), "{invalid}");
        }
        for valid in ["key", "x", "y", "replace"] {
            assert!(prog.var_index(valid).is_some(), "{valid}");
        }
        let mut state = ExecutorState::new(prog, vec![]);
        state.privileged = true;
        let world = logic_test_world("fields");
        let view = WorldView {
            world: &world,
            processor_pos: 0,
            out: &crate::network::outbound::NOOP,
        };
        state.run_tick(Some(&view), state.program.instructions.len());
        assert_eq!(var_num(&state, "result"), 0.);
        assert_eq!(var_num(&state, "sum"), 9.);
        assert_eq!(state.text_buffer, "frogA");
        assert_eq!(var_num(&state, "finished"), 1.);
        assert!(world.strategy.markers.read().is_none());
        for (token, clear) in [
            ("TrUe", true),
            ("1", false),
            ("false", false),
            ("invalid", false),
        ] {
            let p = compile_for(&format!("status {token}"), true, false, version)
                .0
                .unwrap();
            assert!(matches!(&p.instructions[0], Instr::ApplyStatus(spec) if spec.clear == clear));
        }
    }
}
