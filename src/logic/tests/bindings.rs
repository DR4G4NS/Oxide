use super::*;
use crate::network::{codec::Writes, outbound::NOOP};

#[test]
fn runtime_unit_bindings_keep_independent_indices_and_obey_live_permissions() {
    let source = [
        "set selected @dagger",
        "ubind selected",
        "set held @unit",
        "ubind @dagger",
        "ubind selected",
        "ubind @dagger",
        "ubind selected",
        "ubind held",
        "set dagger @nova",
        "ubind dagger",
        "ubind @dagger",
        "ubind 0",
        "ubind @0",
        "ubind \"dagger\"",
        "ubind @air",
        "ubind @nova",
        "ubind @anthicus-missile",
        "ubind @dagger",
        "set selected @nova",
        "ubind selected",
        "ubind null",
        "ubind @dagger",
    ];
    let text = source.join("\n");
    let mut data = Vec::new();
    data.write_i(text.len() as i32).unwrap();
    data.extend(text.as_bytes());
    let mut checks = 0;
    for privileged in [false, true] {
        for schedule in 0..4 {
            let (w, processor_pos) = ubind_world(1);
            let (compiled, warnings) = compile_for(&text, privileged, true, Default::default());
            assert!(warnings.is_empty(), "{warnings:?}");
            let mut state = ExecutorState::new(compiled.unwrap(), vec![]);
            state.privileged = privileged;
            let view = WorldView {
                world: &w,
                processor_pos,
                out: &NOOP,
            };
            data.write_bool(privileged).unwrap();
            data.write_i((source.len() * 20) as i32).unwrap();
            for step in 0..source.len() * 20 {
                let row = step % source.len();
                let enable = match schedule {
                    0 => true,
                    1 => !(3..=16).contains(&row),
                    2 => step % 3 == 0,
                    _ => false,
                };
                w.wave_rules.write().logic_unit_control = enable;
                data.write_bool(enable).unwrap();
                let changes: &[(i32, i16, u8)] = match step {
                    0 => &[
                        (101, 0, 1),
                        (102, 0, 1),
                        (103, 0, 1),
                        (201, 5, 1),
                        (202, 5, 1),
                        (301, 0, 2),
                    ],
                    4 => &[(101, -1, 0), (103, -1, 0)],
                    5 => &[(104, 0, 1), (105, 0, 1)],
                    31 => &[(104, -1, 0), (202, -1, 0)],
                    90 => &[(102, -1, 0), (105, -1, 0)],
                    139 => &[
                        (106, 0, 1),
                        (107, 0, 1),
                        (108, 0, 1),
                        (109, 0, 1),
                        (203, 5, 1),
                    ],
                    217 => &[(107, -1, 0), (201, -1, 0)],
                    316 => &[(110, 0, 1), (204, 5, 1)],
                    _ => &[],
                };
                data.write_b(changes.len() as u8).unwrap();
                for &(id, kind, team) in changes {
                    data.write_i(id).unwrap();
                    data.write_s(kind).unwrap();
                    data.write_b(team).unwrap();
                    if kind < 0 {
                        ubind_remove_unit(&w, id);
                    } else {
                        ubind_insert_unit(&w, id, team, kind, 0.);
                    }
                }
                state.run_tick(Some(&view), 1);
                let result = state.bound_unit.unwrap_or(-1);
                if schedule == 0 && step == 1 {
                    assert_eq!(result, 101);
                }
                if schedule == 0 && step == 5 {
                    assert_eq!(result, 104);
                }
                if schedule == 0 && step == 9 {
                    // Removing the third Dagger moves the last Nova into its group slot.
                    assert_eq!(result, 202);
                }
                if schedule == 0 && (11..=14).contains(&step) {
                    assert_eq!(result, -1);
                }
                if schedule == 1 && step == 9 && !privileged {
                    assert_eq!(result, 101);
                }
                if schedule == 0 && step == 7 {
                    assert_eq!(result, 101);
                    assert!(!w.enemies.contains_key(&101));
                }
                assert!(state.unit_refs.len() <= state.vars.len() + 1);
                data.write_bool(state.vars[state.program.unit_var].isobj)
                    .unwrap();
                data.write_i(result).unwrap();
                data.write_i(state.bind_cursor(0) as i32).unwrap();
                data.write_i(state.bind_cursor(5) as i32).unwrap();
                checks += 1;
            }
        }
    }
    assert_eq!(checks, 3520);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("bindings.bin"), data).unwrap();
    }
}
