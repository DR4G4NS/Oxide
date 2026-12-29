//! Read the complete table after edits over a populated map. An absent
//! derelict team has different placement defaults from an explicit {}.
use super::*;

fn edits() -> Value {
    json!({
        "aiCoreSpawn":false, "protectCores":false, "checkPlacement":false,
        "cheat":true, "fillItems":true, "infiniteResources":true,
        "prebuildAi":true, "buildAi":true, "buildAiTier":0.75, "rtsAi":true,
        "rtsMinSquad":7, "rtsMaxSquad":29, "rtsMinWeight":1.75,
        "unitFactoryActivationDelay":90.5, "unitBuildSpeedMultiplier":0.5,
        "unitDamageMultiplier":1.5, "unitCrashDamageMultiplier":0.125,
        "unitMineSpeedMultiplier":2.0, "unitCostMultiplier":0.75,
        "unitHealthMultiplier":1.25, "blockHealthMultiplier":1.75,
        "blockDamageMultiplier":0.25, "buildSpeedMultiplier":2.75,
        "extraCoreBuildRadius":45.25
    })
}

#[test]
fn team_edits_cover_every_field_and_replace_the_whole_table() {
    let mut data = Vec::new();
    let all = edits();
    let fields = all.as_object().unwrap();
    assert_eq!(fields.len(), 24);
    let base = json!({
        "spawns":[{"type":"dagger","amount":2}],
        "teams":{"0":{"checkPlacement":false},"1":all,"2":{"cheat":true},"255":all}
    })
    .to_string();
    data.write_utf(&base).unwrap();
    for mode in [
        GameMode::Survival,
        GameMode::Sandbox,
        GameMode::Attack,
        GameMode::Pvp,
        GameMode::Editor,
    ] {
        let mut rules = hosted(&base, mode);
        data.write_utf(&serialize_live_rules_json(&base, &rules))
            .unwrap();
        for (i, (field, value)) in fields
            .iter()
            .map(|(key, val)| (key.as_str(), val))
            .chain([("clear", &Value::Null), ("all", &Value::Null)])
            .enumerate()
        {
            let mut table = json!({"1":{(field):value}});
            match i % 4 {
                0 => {
                    table["0"] = json!({});
                    table["7"] = json!({});
                }
                1 => table["255"] = all.clone(),
                2 => table["128"] = json!({"rtsMinSquad":2,"buildAi":true}),
                _ => {}
            }
            data.write_utf(field).unwrap();
            if field == "clear" {
                table = json!({});
            } else if field == "all" {
                table = json!({});
                for id in 0..=u8::MAX {
                    table[id.to_string()] = json!({
                        "rtsMinSquad": i32::from(id)+8,
                        "unitCostMultiplier":0.75,
                        "cheat":id==255,
                    });
                }
            }
            data.write_utf(&json!({"teams":table}).to_string()).unwrap();
            rules.set_global_rule("teams", &table).unwrap();
            assert!(!rules.team_rule(2).cheat);
            assert_eq!(rules.team_rule(0).check_placement, table.get("0").is_some());
            assert_eq!(rules.team_rule(255).cheat, table.get("255").is_some());
            let raw = serialize_live_rules_json(&base, &rules);
            assert!(
                raw.len() <= u16::MAX as usize,
                "{field}: {} bytes",
                raw.len()
            );
            let frame = crate::network::wire::encode_set_rules_frame(&raw).unwrap();
            data.extend(frame);
            let loaded = parse_wave_rules(&raw);
            assert_eq!(rules.team_rules, loaded.team_rules);
            for id in 0..=u8::MAX {
                assert_eq!(
                    rules.team_rule(id),
                    loaded.team_rule(id),
                    "team {id} after {field}"
                );
            }
            data.write_utf(&serialize_live_rules_json(&base, &loaded))
                .unwrap();
        }
    }
    if let Some(path) = std::env::var_os("OXIDE_RULE_FIXTURES") {
        std::fs::write(PathBuf::from(path).join("team-edits.bin"), data).unwrap();
    }
}

#[test]
fn legacy_team_patches_and_new_assignments_survive_admin_reload() {
    use crate::state::administration::Administration;
    let path =
        std::env::temp_dir().join(format!("oxide-team-overrides-{}.json", std::process::id()));
    let edit = json!({"1":{"cheat":true}});
    std::fs::write(&path, json!({"rules_overrides":{"teams":edit}}).to_string()).unwrap();
    let read = |patch: bool, active: bool| {
        let admin = Administration::with_file(path.clone());
        let mut rules = parse_wave_rules("{teams:{1:{buildSpeedMultiplier:2},3:{rtsAi:true}}}");
        apply_global_rules(&mut rules, &admin);
        assert_eq!(rules.team_rule(1).cheat, active);
        assert_eq!(rules.team_rule(3).rts_ai, patch);
        assert_eq!(
            rules.team_rule(1).build_speed_multiplier,
            if patch { 2. } else { 1. }
        );
        admin
    };
    let admin = read(true, true);
    admin
        .store_override("teams", json!({"1":{"unitCostMultiplier":2.}}), true)
        .unwrap();
    let admin = read(true, true);
    assert_eq!(
        admin.stored_rules().values["teams"]["1"]["unitCostMultiplier"],
        2.
    );
    admin.apply_rules_override("teams", edit.clone()).unwrap();
    admin
        .apply_rules_override("waveSpacing", json!(135.))
        .unwrap();
    let admin = read(false, true);
    admin
        .store_override(
            "teams",
            json!({"0":{"cheat":true},"1":{"rtsAi":true}}),
            true,
        )
        .unwrap();
    let admin = read(false, true);
    let mut restored = parse_wave_rules("{}");
    apply_global_rules(&mut restored, &admin);
    assert!(restored.team_rule(1).rts_ai);
    assert!(restored.team_rule(0).cheat);
    assert!(!restored.team_rule(0).check_placement);
    assert!(!restored.team_rule(0).protect_cores);
    admin.apply_rules_override("teams", json!({})).unwrap();
    let admin = read(false, false);
    assert!(admin.remove_rules_override("teams"));
    assert_eq!(
        read(true, false).rules_overrides_snapshot(),
        [("waveSpacing".to_string(), json!(135.))]
    );
    std::fs::remove_file(path).unwrap();
}
