use super::*;
use crate::network::{
    codec::Writes,
    outbound::NOOP,
    units::{parse_wave_rules, serialize_live_rules_json},
};

#[test]
fn headless_messages_and_clientdata_obey_processor_privileges_and_compilation_rules() {
    let world = logic_test_world("logic-mission");
    let view = WorldView {
        world: &world,
        processor_pos: 0,
        out: &NOOP,
    };
    let mut data = Vec::new();
    let mut cases = 0;
    let mut run = |message: &str, kind: &str, privileged: bool, enabled: bool| {
        let source = format!("set before @counter\nclientdata \"test\" payload 1\nset after @counter\nprint \"{message}\"\nmessage {kind} 3 result\nstop");
        let (program, diagnostics) = compile_processor(&source, privileged, enabled);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let program = program.unwrap();
        let count = program.instructions.len();
        assert_eq!(count, if privileged && !enabled { 5 } else { 6 });
        assert_eq!(
            program.var_index("payload").is_some(),
            privileged && enabled
        );
        let mut state = ExecutorState::new(program, vec![]);
        state.privileged = privileged;
        // The flag gates assembly. Changing it later cannot shift a running program.
        let initial = "previous mission";
        {
            let mut rules = world.wave_rules.write();
            rules.details.mission = Some(initial.to_owned());
            rules.details.allow_logic_data = !enabled;
        }
        state.run_tick(Some(&view), count);
        assert_eq!(var_num(&state, "before"), 1.);
        assert_eq!(var_num(&state, "after"), (count - 3) as f64);
        let success = var_num(&state, "result");
        if privileged {
            assert_eq!(success, 1.);
            assert!(state.text_buffer.is_empty());
        } else {
            assert!(success.is_nan());
            assert_eq!(state.text_buffer, message);
        }
        let raw = serialize_live_rules_json("{}", &world.wave_rules.read());
        let mission = parse_wave_rules(&raw).details.mission.unwrap();
        if !privileged || kind != "mission" {
            assert_eq!(mission, initial);
        } else if message == "ready :ok:" {
            assert_eq!(mission, "ready \u{e800}");
        } else if !message.contains(':') {
            assert_eq!(mission, message);
        }
        data.write_utf(&source).unwrap();
        data.write_bool(privileged).unwrap();
        data.write_bool(enabled).unwrap();
        data.write_i(count as i32).unwrap();
        data.write_d(var_num(&state, "before")).unwrap();
        data.write_d(var_num(&state, "after")).unwrap();
        data.write_d(success).unwrap();
        data.write_utf(&state.text_buffer).unwrap();
        data.write_utf(&mission).unwrap();
        cases += 1;
    };
    for kind in ["mission", "notify", "announce", "toast"] {
        for privileged in [false, true] {
            for enabled in [false, true] {
                for message in [
                    "",
                    "Hold sector Ω",
                    "ready :ok:",
                    ":ok::cancel: :ok:",
                    "before:unknown:ok:after",
                    "time 9:03",
                    "@unknown",
                ] {
                    run(message, kind, privileged, enabled);
                }
            }
        }
    }
    for row in include_str!("../../game/logic_icons.tsv").lines().skip(1) {
        let (name, _) = row.split_once('\t').unwrap();
        run(&format!(":{name}:"), "mission", true, false);
    }
    assert_eq!(cases, 250);
    if let Some(path) = std::env::var_os("OXIDE_RULE_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(path).join("messages.bin"), data).unwrap();
    }
}
