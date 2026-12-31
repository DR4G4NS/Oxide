//! SetRuleI accepts runtime values. Variables, quoted strings, block and
//! unit constants can have identical spellings but distinct behaviour.
use super::{compile_for, logic_test_world, ExecutorState, WorldView};
use crate::network::{
    codec::Writes,
    outbound::NOOP,
    units::{parse_wave_rules, serialize_live_rules_json},
};
use std::sync::atomic::Ordering::Relaxed;

#[test]
fn processor_rules_use_runtime_content_and_persist_without_rebroadcasting() {
    let world = logic_test_world("processor-rules");
    let initial = serialize_live_rules_json("{}", &world.wave_rules.read());
    let mut data = vec![];
    data.write_utf(&initial).unwrap();
    let mut trial = |code: &str| {
        *world.wave_rules.write() = parse_wave_rules(&initial);
        world.game_state.wave.store(5, Relaxed);
        *world.game_state.wave_time.write() = 173.;
        world.game_state.rules_dirty.store(false, Relaxed);
        let program = compile_for(code, true, true, world.game_state.simulation_version)
            .0
            .unwrap();
        let n = program.instructions.len();
        let mut state = ExecutorState::new(program, vec![]);
        state.privileged = true;
        state.run_tick(
            Some(&WorldView {
                world: &world,
                processor_pos: 0,
                out: &NOOP,
            }),
            n,
        );
        assert!(!world.game_state.rules_dirty.load(Relaxed), "{code}");
        let live = serialize_live_rules_json("{}", &world.wave_rules.read());
        let saved = serialize_live_rules_json("{}", &parse_wave_rules(&live));
        data.write_utf(code).unwrap();
        data.write_i(n as i32).unwrap();
        data.write_i(world.game_state.wave.load(Relaxed) as i32)
            .unwrap();
        data.write_f(*world.game_state.wave_time.read()).unwrap();
        data.write_b(world.game_state.rules_dirty.load(Relaxed) as u8)
            .unwrap();
        data.write_utf(&live).unwrap();
        data.write_utf(&saved).unwrap();
    };
    let commands = include_str!("enums.tsv")
        .lines()
        .find(|line| line.starts_with("setrule\t"))
        .unwrap()
        .split('\t')
        .nth(2)
        .unwrap();
    for key in commands.split_whitespace() {
        match key {
            "mapArea" => trial("setrule mapArea 0 0 0 32 32"),
            "ban" | "unban" => {
                for name in [
                    "conveyor",
                    "copper-wall",
                    "disrupt",
                    "dagger",
                    "oct",
                    "flare",
                ] {
                    let before = if key == "unban" {
                        format!("setrule ban @{name}\n")
                    } else {
                        String::new()
                    };
                    for operand in [
                        format!("@{name}"),
                        name.into(),
                        format!("\"{name}\""),
                        "choice".into(),
                    ] {
                        trial(&format!(
                            "{before}set choice @{name}\nsetrule {key} {operand}"
                        ));
                    }
                }
                for (kind, id) in [("block", 257), ("unit", 24), ("item", 0)] {
                    trial(&format!(
                        "lookup {kind} value {id}\nsetrule ban value\nsetrule {key} value"
                    ));
                }
            }
            _ => {
                for (value, team) in [
                    ("0", "0"),
                    ("1", "@sharded"),
                    ("-2.25", "255"),
                    ("0.000001", "2.8"),
                    ("93.25", "side"),
                    ("1e10", "@crux"),
                    ("null", "-1"),
                    ("@dagger", "256"),
                    ("@sharded", "@dagger"),
                ] {
                    trial(&format!(
                        "set side @crux\nsetrule {key} {value} {team} 0 0 0"
                    ));
                }
            }
        }
    }
    trial("packcolor ink 0.25 0.75 0.5 0.375\nsetrule ambientLight ink");
    for name in ["@Dagger", "@arklyid", "@dAgGeR", "@1"] {
        trial(&format!("setrule ban {name}"));
    }
    for name in ["@neoplastic", "@SHARDED", "sharded", "crux", "@derelict"] {
        trial(&format!("setrule unitDamage 3.25 {name}"));
    }
    let content = content(&world);
    if let Some(dir) = std::env::var_os("OXIDE_RULE_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("logic-rules.bin"), data).unwrap();
        std::fs::write(std::path::Path::new(&dir).join("rule-content.bin"), content).unwrap();
    }
}

fn content(world: &crate::network::world::DynamicWorld) -> Vec<u8> {
    use crate::game::{block_names::block_name_from_id, unit_types::UNIT_NAMES};
    let view = WorldView {
        world,
        processor_pos: 0,
        out: &NOOP,
    };
    let mut data = vec![];
    let mut counts = [0; 2];
    for (kind, index, name) in (0..447)
        .map(|n| ("block", n, block_name_from_id(n).unwrap()))
        .chain(UNIT_NAMES.iter().map(|&(n, name)| ("unit", n, name)))
    {
        let source = format!("set key @{name}\nsetrule ban key\nsetrule unban key\nlookup {kind} key {index}\nsetrule ban key\nsetrule unban key");
        data.write_utf(&source).unwrap();
        let program = compile_for(&source, true, true, world.game_state.simulation_version)
            .0
            .unwrap();
        assert_eq!(program.instructions.len(), 6);
        let mut state = ExecutorState::new(program, vec![]);
        state.privileged = true;
        for step in 0..6 {
            state.run_tick(Some(&view), 1);
            let rules = world.wave_rules.read();
            if matches!(step, 1 | 4) {
                for items in [&rules.banned_blocks, &rules.banned_units] {
                    assert!(items.len() <= 1);
                    counts[usize::from(step == 4)] += items.len();
                    data.write_s(items.first().copied().unwrap_or(-1)).unwrap();
                }
            } else {
                assert!(rules.banned_blocks.is_empty() && rules.banned_units.is_empty());
            }
        }
    }
    assert_eq!(counts, [509, 318]);
    data
}
