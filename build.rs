//! Keep the unit registry available in const contexts (including default waves).
use std::{env, fmt::Write, fs, path::PathBuf};

fn main() {
    let table = "src/game/unit_stats.tsv";
    println!("cargo:rerun-if-changed={table}");
    let data = fs::read_to_string(table).expect("read unit stats");
    let mut lines = data.lines();
    let keys: Vec<_> = lines
        .next()
        .unwrap()
        .strip_prefix("# id ")
        .unwrap()
        .split_whitespace()
        .collect();
    let mut rows = String::from("[\n");
    for (index, line) in lines.enumerate() {
        let mut values = line.split('\t');
        assert_eq!(
            values.next().unwrap().parse::<usize>().unwrap(),
            index,
            "unit id out of order"
        );
        rows.push_str("UnitStats {");
        for key in &keys {
            let value = values.next().expect("missing unit stat");
            assert!(
                matches!(value, "true" | "false") || value.parse::<f32>().is_ok_and(f32::is_finite)
            );
            write!(&mut rows, "{key}: {value},").unwrap();
        }
        assert!(values.next().is_none(), "extra unit stat");
        rows.push_str("},\n");
    }
    rows.push(']');
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("unit_stats.rs"), rows).expect("write unit registry");
}
