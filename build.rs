//! Turn the initialized registries into typed const tables.
use std::{env, fmt::Write, fs, path::PathBuf};

fn main() {
    generate_stats("unit", "UnitStats");
    generate_stats("unit_movement", "UnitMovement");
    generate_stats("environment", "EnvironmentStats");
    generate_stats("block", "BlockStats");
    generate_stats("block_placement", "BlockPlacement");
    generate_stats("block_pathing", "BlockPathing");
    generate_stats("item", "ItemStats");
    generate_stats("color", "ColorStats");
    generate_stats("liquid", "LiquidStats");
    generate_stats("bullet", "BulletStats");
    generate_stats("projector", "ProjectorStats");
    generate_stats("force", "ForceStats");
    generate_stats("shockwave", "ShockwaveStats");
    generate_stats("regen", "RegenStats");
    generate_stats("repair", "RepairStats");
    generate_stats("door", "DoorStats");
    generate_stats("pad", "PadStats");
    generate_stats("field", "FieldStats");
    generate_stats("barrier", "BarrierStats");
    generate_stats("driver", "DriverStats");
    generate_stats("payload", "PayloadStats");
    generate_stats("construction", "ConstructionStats");
    generate_stats("source", "SourceStats");
    generate_stats("transport", "TransportStats");
    generate_stats("transport1605", "TransportStats");
    generate_stats("support", "SupportStats");
    generate_stats("turret", "TurretStats");
    generate_stats("ordnance", "OrdnanceStats");
    generate_stats("barrel", "BarrelStats");
    generate_stats("mount", "MountStats");
}

fn generate_stats(name: &str, ty: &str) {
    let table = match name {
        "block_placement" | "block_pathing" | "unit_movement" => format!("src/game/{name}.tsv"),
        _ => format!("src/game/{name}_stats.tsv"),
    };
    println!("cargo:rerun-if-changed={table}");
    let data = fs::read_to_string(table).expect("read content stats");
    let mut lines = data.lines();
    let header = lines.next().expect("content stats header");
    // These files use the original exporter's human-readable headers.
    let keys: Vec<_> = match name {
        "block_placement" => "size group replaceable always_replace rotate quick_rotate privileged any_replace family kind synthetic allow_repair instant_build breakable overlap can_pick_up can_create_payload",
        "block_pathing" => "synthetic fills_tile force_dark is_static",
        "unit_movement" => "hit_size physics allow_leg_step leg_physics_layer flying naval",
        _ => header.strip_prefix("# id").expect("content stats keys"),
    }.split_whitespace().collect();
    let mut rows = String::from("[\n");
    for (index, line) in lines.enumerate() {
        let mut values = line.split('\t');
        assert_eq!(
            values.next().unwrap().parse::<usize>().unwrap(),
            index,
            "{name} id out of order"
        );
        write!(&mut rows, "{ty} {{").unwrap();
        for key in &keys {
            let value = values.next().expect("missing content stat");
            if name == "block_placement" && *key == "group" {
                let group = [
                    "none",
                    "walls",
                    "projectors",
                    "turrets",
                    "transportation",
                    "power",
                    "liquids",
                    "drills",
                    "units",
                    "logic",
                    "payloads",
                    "heat",
                ]
                .iter()
                .position(|&g| g == value)
                .expect("official block group");
                write!(&mut rows, "group: {group},").unwrap();
                continue;
            }
            if name == "block_placement" && *key == "kind" {
                let kind = match value {
                    "ordinary" => "Ordinary",
                    "core" => "Core",
                    "belt" => "Conveyor",
                    "stack" => "Stack",
                    "wall" => "StaticWall",
                    "clearWall" => "ClearWall",
                    "clearOre" => "ClearOre",
                    other => panic!("invalid replacement rule {other}"),
                };
                write!(&mut rows, "kind: Replacement::{kind},").unwrap();
                continue;
            }
            if name == "unit" && *key == "wave_ai" {
                let kind = value
                    .strip_suffix("AI")
                    .expect("unexpected unit controller");
                assert!(!kind.is_empty() && kind.bytes().all(|c| c.is_ascii_alphabetic()));
                write!(&mut rows, "wave_ai: WaveAI::{kind},").unwrap();
                continue;
            }
            // A zero-speed spawnUnit carrier can have an unbounded nominal lifetime.
            if name == "bullet" && *key == "lifetime" && value == "Infinity" {
                rows.push_str("lifetime: f32::INFINITY,");
                continue;
            }
            assert!(
                matches!(value, "true" | "false") || value.parse::<f32>().is_ok_and(f32::is_finite)
            );
            if name == "unit_movement" && *key == "hit_size" {
                // Preserve the Java float even when its TSV spelling contains
                // more digits than the shortest Rust literal.
                let bits = value.parse::<f32>().unwrap().to_bits();
                write!(&mut rows, "hit_size: f32::from_bits({bits}),").unwrap();
            } else {
                write!(&mut rows, "{key}: {value},").unwrap();
            }
        }
        assert!(values.next().is_none(), "extra content stat");
        rows.push_str("},\n");
    }
    rows.push(']');
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join(format!("{name}_stats.rs")), rows).expect("write content registry");
}
