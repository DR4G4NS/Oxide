use super::*;
use crate::network::codec::Writes;

#[test]
fn lexer_retains_the_program_counter_around_escapes_comments_and_labels() {
    let src = r#"set value "🚀;#\"\\\n\u03a9\uD83D\uDE80"; jump finish always 0 0
        set value "bad"; # skipped
        finish:; print value"#;
    let state = run(src, 1, 3);
    assert_eq!(state.text_buffer, "🚀;#\"\\\nΩ🚀");
    assert_eq!(state.counter, 4);
    for invalid in [
        "jump missing always 0 0",
        "again:;again:;noop",
        r#"print "unterminated"#,
        r#"set value "\uZZ99""#,
        r#"set value "no"space"#,
    ] {
        let (program, messages) = compile_report(invalid);
        assert!(program.is_none(), "{invalid}");
        assert!(messages.iter().any(|m| m.contains("line 1")));
    }
    let state = run(
        "set value 2;repeat:;op mul value value 3;jump repeat lessThan value 50",
        1,
        7,
    );
    assert_eq!(var_num(&state, "value"), 54.);
    let too_long = "noop;".repeat(1001);
    assert_eq!(compile(&too_long).unwrap().instructions.len(), 1000);
}

#[test]
fn operation_types_shifts_and_rounding_survive_subsequent_instructions() {
    let state = run(
        r#"op div bad 3 0; op strictEqual isnull bad null
        op shl high 3 65; op ushr low -4 -63; op shr down -2 128
        op not inv 0 0; op sign zero 0 0; op round half -1.5 0
        op equal same @copper @lead; jump done equal "left" "right"; set ok 1; done:"#,
        1,
        11,
    );
    for (name, number) in [
        ("high", 6.),
        ("low", 9_223_372_036_854_775_808.),
        ("down", -2.),
        ("inv", -1.),
        ("zero", 0.),
        ("half", -1.),
        ("isnull", 1.),
        ("same", 0.),
        ("ok", 1.),
    ] {
        assert_eq!(var_num(&state, name), number, "{name}");
    }
}

#[test]
fn assembler_source_limits_literal_bits_and_control_flow_follow_each_step() {
    let mut cases=vec![
        ("set value 1; op add value value 1; jump 1 lessThan value 4".to_string(),16),
        ("set value 1\rop add value value 1\r\njump 1 lessThan value 4".into(),16),
        ("set value 1#not a variable;set value -1\nop add value value 2".into(),7),
        ("set value 0;scan:;op add value value 1;jump scan lessThan value 4;op mul value value 2".into(),15),
        ("jump endBlock always 0 0; set value 5; endBlock:; set value 22".into(),5),
        ("set value 0;jump past always 0 0;set value 7;past:".into(),8),
        (r#"set value "A \"quoted\" key"; set value "\u03A9\n\uD83D\uDE00";set value "\\n";set value "#.to_string()+r#""\u0000\z""#,8),
        (r###"set value "##;#;;"; # note;set value 2
set value "other;#""###.into(),7),
        ("op atan2 value 4 5;op dst value 3 4".into(),4),
        ("set value \"unclosed".into(),1),
        ("set value \"a\nb\"".into(),1),
        ("set value \"a\"b".into(),1),
        ("set value a\"b\"".into(),1),
        (r#"set value "\u0Qaa""#.into(),1),
        (r#"set value "\u0""#.into(),1),
        ("again:;noop;again:;set value 1".into(),1),
        ("jump missing always 0 0".into(),1),
        ("noop;".repeat(999)+"set value 1;set value 2",1002),
        ("noop;".repeat(1000)+"jump missing always 0 0",2),
    ];
    for text in [
        r#"set value "\u０３Ａ９\u０３ａ９""#,
        r#"set value "\u٠٢٤۶""#,
        r#"set value "\u0𝟘0""#,
        "jump -2147483648 always 0 0",
        "jump 𝟙 always 0 0",
    ] {
        cases.push((text.into(), 1));
    }
    for page in ["０２", "+٠२", "-２"] {
        cases.push((format!("jump {page} always 0 0;set value 5;set value 8"), 3));
    }
    for i in [-5, -1, 0, 1, 2, 3, 4, 99, 1000] {
        cases.push((
            format!("op add value value 1;jump {i} always 0 0;set value 9"),
            6,
        ));
    }
    for n in [13, 14, 15, 16] {
        for end in ["", ";", "\n"] {
            cases.push((format!("set value {}{end}", vec!["1"; n].join(" ")), 1));
        }
    }
    for n in [499, 500, 501] {
        cases.push((
            (0..n).map(|i| format!("l{i}:;")).collect::<String>() + "set value 9",
            1,
        ));
    }
    for n in [65534, 65535, 65536] {
        cases.push((format!("set value \"{}\"", "a".repeat(n)), 1));
    }
    for token in [
        "@e",
        "@pi",
        "π",
        "@degToRad",
        "@radToDeg",
        "１",
        "+１",
        "١٢.٣",
        "१e۲",
        "1e-२",
        "+.۴",
        "1٢٣.4",
        "0.12345678901234567٩0",
        "0.123456789012345678٩",
        "0xＦF",
        "0x００００００００００００００００１",
        "0x0ＦＦＦＦＦＦＦＦＦＦＦＦＦＦＦＦ",
        "-0x１ａ",
        "0b١٠١",
        "0b𝟙",
        "%ＦＦＤＡ１０",
        "%０１０２0３０４",
        "%-1+aff",
        "%𝟙ffff",
        "%0𝟙fff",
        "0x8000000000000000",
        "0xffffffffffffffff",
        "-0xffffffffffffffff",
        "+0b0110",
        "-0b101",
        "0x00000000000000000a",
        "0b2",
        "0x",
        "0x10000000000000000",
        "%ffda10",
        "%ffcc3300",
        "%9DFFFF",
        "%ffxXff",
        "%[missing]",
        "%[red]",
        "%[RED]",
        "1",
        "-3.5",
        ".25",
        "1.0e4",
        "1e-5",
        "1.0298041701316833",
        "1.0899813771247864",
        "0.0000000000000000005",
        "12.345678901234567890987654321",
        "17.625f",
        "8F",
        "-.25e+3",
        "0.12345678901234567890x",
        "9223372036854775808",
        "-9223372036854775808",
        "9223372036854775807",
        "-0.0",
        "NaN",
        "Infinity",
        "-1e1000",
        "true",
        "false",
        "null",
        "@clientCurrentMusic",
        "@clientMusicPlaying",
        "@clientLocale",
        "@clientTeam",
        "@clientMobile",
        "@clientUnit",
        "@clientName",
    ] {
        cases.push((format!("set value {token}"), 1));
    }
    for row in include_str!("../../game/logic_colors.tsv").lines().skip(1) {
        let token = row.split_once('\t').unwrap().0;
        cases.push((format!("set value {token}"), 1));
    }
    for op in "add sub mul div idiv mod emod pow equal notEqual land lessThan lessThanEq greaterThan greaterThanEq strictEqual shl shr ushr or and xor not max min angle angleDiff len noise abs sign log logn log10 floor ceil round sqrt sin cos tan asin acos atan".split_ascii_whitespace() {
        for (a,b) in [
            ("0","0"), ("-1","0"), ("0","-1"), ("1","1"), ("1","-1"), ("-1","1"),
            ("0.25","-3"),("-0.5","-0.5"),("0.49999999999999994","7"),("-1.5","1.5"),
            ("-3.5","3.5"),("-7","4"), ("-8","64"),("3","65"),("-4","63"),
            ("-4","128"),("-4","-63"),("2147483649","-128"), ("55.4","540.12"),
            ("0x8000000000000000","-1"),("1e30","-1e26"),("1e-30","1e-31"),
            ("3.141592653589793","2.718281828459045"),("1","1.000001"),
            ("0.98","4.327"),("0.000031","1.414"),("-359.97","0.031"),
            ("123456789.0123","987654321.0987"), ("-1e25","-1e20"), ("90","359.99")
        ] {
            cases.push((format!("op {op} value {a} {b}"),1));
        }
    }
    for op in ["equal", "notEqual", "strictEqual"] {
        for (a, b) in [
            ("null", "0"),
            ("1", "@copper"),
            ("@copper", "@copper"),
            ("@copper", "@lead"),
            ("@alpha", "@sharded"),
            (r#""a""#, r#""a""#),
            (r#""a""#, r#""b""#),
            ("@phase-fabric", "null"),
            ("null", "null"),
        ] {
            cases.push((
                format!(
                    "op {op} value {a} {b}; jump 3 {op} {a} {b}; set value 0;op add value value 2"
                ),
                4,
            ));
        }
    }
    let mut data = vec![];
    let mut counts = [0; 3];
    for (source, steps) in cases {
        counts[0] += 1;
        data.write_i(source.len() as i32).unwrap();
        data.extend_from_slice(source.as_bytes());
        let Some(program) = compile(&source) else {
            counts[1] += 1;
            data.write_i(-1).unwrap();
            continue;
        };
        data.write_i(program.instructions.len() as i32).unwrap();
        data.write_i(steps).unwrap();
        let mut state = ExecutorState::new(program, vec![]);
        state.privileged = true;
        for _ in 0..steps {
            state.run_tick(None, 1);
            counts[2] += 1;
            data.write_d(state.vars[state.program.counter_var].numval)
                .unwrap();
            let value = state.program.var_index("value").map(|i| &state.vars[i]);
            match value {
                Some(v) if !v.isobj => {
                    data.write_b(1).unwrap();
                    data.write_d(v.numval).unwrap();
                }
                Some(LVar {
                    objval: LObject::Str(text),
                    ..
                }) => {
                    data.write_b(2).unwrap();
                    data.write_utf(text).unwrap();
                }
                _ => data.write_b(0).unwrap(),
            }
        }
    }
    assert_eq!(counts, [1586, 21, 2776]);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("source.bin"), data).unwrap();
    }
}
