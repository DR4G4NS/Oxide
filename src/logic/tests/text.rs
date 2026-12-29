use super::*;
use crate::network::codec::Writes;

fn programs() -> Vec<String> {
    let mut cases = Vec::new();
    for left in 0..10 {
        for right in 0..10 {
            cases.push(format!(
                "print \"🌊 {{{left}}} / {{{right}}}\"\nformat 7\nformat 2.5\nformat \"ignored\""
            ));
        }
    }
    for prefix in [0, 1, 392, 396, 397, 398, 399, 400] {
        let pad = ".".repeat(prefix);
        for pair in [
            [55357, 56832],
            [55356, 57098],
            [55296, 56320],
            [56319, 57343],
            [55296, 65],
            [56320, 55296],
        ] {
            cases.push(format!(
                "print \"{pad}x\"\nprintchar {}\nprintchar {}\nprintchar 90",
                pair[0], pair[1]
            ));
        }
        cases.push(format!("print \"{pad}🌊Z\"\nprintchar 55"));
        cases.push(format!(
            "print \"{pad}{{0}}\"\nformat \"A🚀B\"\nprintchar 75"
        ));
        cases.push(format!(
            "print \"{pad}{{1}}\"\nformat 999999\nprint 12345.875"
        ));
    }
    for src in [
        "print \"{a} {10} {0}x {0} {2}\"\nformat -3.25\nformat @copper\nformat \"a\"",
        "printchar 55357\nprintflush null\nprintchar 56832\nprint \"!\"",
        "printchar 55357\nprint \"{0}\"\nprintchar 56832\nformat \"\"",
        "printchar -1.5\nprintchar 65536\nprintchar 1e30\nprintchar -1e30",
        "printchar 55357\nprintchar 56832\nprintchar 55296\nprintchar 55296\nprintchar 56320",
        "printchar @copper\nprintchar @dagger\nprintchar @water\nprintchar @air",
        "print \"a{1}{0} {x}\"\nformat \"{1}\"\nformat 7\nformat \"Ø\"",
        "print \"{2} --> {1} --> {0}\"\nformat null\nformat true\nformat 3.25",
    ] {
        cases.push(src.to_owned());
    }
    for value in [
        "0.999999",
        "1.000009",
        "1.000011",
        "-0.000009",
        "-0.00001",
        "-0.0001",
        "0.001",
        "-1.00000001",
        "12345678.25",
        "9876543.5",
        "3.141592653589793",
        "0.9000001234",
        "-9999999.75",
        "1e25",
        "1e-10",
        "1234567890.125",
    ] {
        cases.push(format!("print {value}\nprint \" = {{0}}\"\nformat {value}"));
    }
    for name in [
        "center",
        "top",
        "bottom",
        "left",
        "right",
        "topLeft",
        "topRight",
        "bottomLeft",
        "bottomRight",
    ] {
        cases.push(format!("set {name} 75\nprint {name}\nprint @{name}"));
    }
    cases
}

#[test]
fn alignment_names_without_the_prefix_are_writable() {
    let state = run(
        "set left 22\nset right 3\nop sub center left right\nprint center\nprint @center",
        1,
        5,
    );
    assert_eq!(state.text_buffer, "191");
}

#[test]
fn processor_print_and_format_preserve_utf16_units_between_instructions() {
    let mut bytes = vec![];
    let mut totals = [0usize; 3];
    for code in programs() {
        let program = compile(&code).unwrap();
        let steps = program.instructions.len();
        let mut state = ExecutorState::new(program, vec![]);
        bytes.write_utf(&code).unwrap();
        bytes.write_us(steps as u16).unwrap();
        totals[0] += 1;
        for _ in 0..steps {
            state.run_tick(None, 1);
            let units = state.text_units();
            bytes.write_us(units.len() as u16).unwrap();
            for &u in &units {
                bytes.write_us(u).unwrap();
            }
            totals[1] += 1;
            totals[2] += units.len();
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("text.bin"), bytes).unwrap();
    }
    assert_eq!(totals, [205, 764, 81943]);
}
