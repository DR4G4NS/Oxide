use super::*;
use serde_json::json;

#[test]
fn explicit_lighting_and_color_survive_live_updates() {
    let mut r = parse_wave_rules(
        r##"{"ambientLight":"#233198ac","lighting":true,"musicVolume":0.3,"pauseDisabled":true}"##,
    );
    assert_eq!(
        r.ambient_light,
        Some([35., 49., 152., 172.].map(|x| x / 255.))
    );
    assert!(r.lighting && r.pause_disabled);
    assert_eq!(r.music_volume, 0.3);
    assert_eq!(
        parse_wave_rules(&serialize_live_rules_json("{}", &r)).ambient_light,
        r.ambient_light
    );
    for bad in ["red", "abcdefghi", "ffffffzx", ""] {
        assert!(r
            .set_global_rule("ambientLight", &serde_json::json!(bad))
            .is_err());
    }
    r.set_global_rule("ambientLight", &serde_json::json!("102030"))
        .unwrap();
    assert_eq!(r.ambient_light.unwrap()[3], 1.);
    assert_eq!(parse_wave_rules("{}").ambient_light, None);
}

#[test]
fn global_scalar_types_round_trip_through_the_live_rules_serializer() {
    let defaults = WaveRules::default();
    let encoded = serialize_live_rules_json("{}", &defaults);
    let value: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    let mut edited = defaults.clone();
    for (key, v) in value.as_object().unwrap() {
        edited
            .set_global_rule(key, v)
            .unwrap_or_else(|e| panic!("{key}: {e}"));
    }
    assert_eq!(edited, defaults);
}

#[test]
fn explicit_map_rules_override_the_mode_and_the_server_keeps_the_raw_countdown() {
    let preset = WaveRules {
        waves_enabled: true,
        unit_build_speed_multiplier: 2.0,
        enemy_core_build_radius: 600.0,
        ..Default::default()
    };
    let (mut rules, diagnostics) = parse_wave_rules_with_defaults(
        MapRuleSource::parse("{waves:false,unitBuildSpeedMultiplier:3,waveSpacing:8000}"),
        &preset,
    );
    assert!(diagnostics.is_empty());
    assert!(!rules.waves_enabled);
    assert_eq!(rules.unit_build_speed_multiplier, 3.0);
    assert_eq!(rules.enemy_core_build_radius, 600.0);
    assert_eq!(rules.initial_wave_spacing, 16_000.0);
    for (key, value, countdown) in [
        ("waveSpacing", 9000, 18_000.0),
        ("initialWaveSpacing", 7000, 7000.0),
        ("waveSpacing", 800, 7000.0),
        ("initialWaveSpacing", 0, 1600.0),
    ] {
        rules.set_global_rule(key, &json!(value)).unwrap();
        assert_eq!(rules.initial_wave_spacing, countdown);
        let live = serialize_live_rules_json("{}", &rules);
        let round_trip = parse_wave_rules(&live);
        assert_eq!(round_trip.initial_wave_spacing, countdown);
        assert_eq!(
            round_trip.initial_wave_spacing_setting,
            rules.initial_wave_spacing_setting
        );
    }
}

#[test]
fn global_rule_errors_do_not_partially_mutate_the_simulation() {
    let mut rules = parse_wave_rules("{teams:{1:{buildSpeedMultiplier:1.75}}}");
    let before = rules.clone();
    for (key, value) in [
        ("unknown", json!(1)),
        ("waveTeam", json!(256)),
        ("buildSpeedMultiplier", json!(1e90)),
        ("fog", json!("true")),
        ("winWave", json!(2.5)),
        ("bannedUnits", json!(["dagger", "invalid-unit"])),
        ("bannedBlocks", json!(["no-such-block"])),
        (
            "teams",
            json!({"1":{"infiniteResources":true},"2":{"buildSpeedMultiplier":"bad"}}),
        ),
        ("loadout", json!([{"item":"unknown","amount":10}])),
    ] {
        assert!(rules.set_global_rule(key, &value).is_err(), "{key}");
        assert_eq!(rules, before);
    }
    rules
        .assign_teams(&json!({"1":{"infiniteResources":true}}), true)
        .unwrap();
    assert!(rules.team_rule(1).infinite_resources);
    assert_eq!(rules.team_rule(1).build_speed_multiplier, 1.75);
    rules
        .set_global_rule("teams", &json!({"1":{"infiniteResources":true}}))
        .unwrap();
    assert!(rules.team_rule(1).infinite_resources);
    assert_eq!(rules.team_rule(1).build_speed_multiplier, 1.);
    let before = rules.clone();
    assert!(rules
        .assign_teams(&json!({"1":{"cheat":true},"2":{"rtsMinSquad":1.75}}), true)
        .is_err());
    assert_eq!(rules, before);
}

#[test]
fn metadata_validation_rejects_invalid_nested_values_without_mutation() {
    let mut rules = parse_wave_rules(
        r#"{mission:Hold,sector:erekir-91,modeName:Valley,
        researched:{values:[duo,dagger,duo]},tags:{key:{class:java.lang.String,value:123}},
        planetBackground:{zoom:2,planet:erekir}}"#,
    );
    assert_eq!(rules.details.tags["key"], "123");
    assert_eq!(rules.details.researched, ["duo", "dagger"]);
    assert_eq!(rules.details.sector.as_deref(), Some("erekir-91"));
    let before = rules.clone();
    for (key, value) in [
        ("planet", json!("unknown")),
        ("sector", json!("serpulo-272")),
        ("sector", json!("erekir-92")),
        ("sector", json!("sun-0")),
        ("allowLogicData", json!(1)),
        ("modeName", json!({})),
        ("ambientMusic", json!(["ok", 3])),
        ("planetBackground", json!({"zoom":2.3,"camUp":{"y":"no"}})),
        ("planetBackground", json!({"class":"invalid"})),
        ("backgroundSpeed", json!(1e300)),
        ("dynamicColor", json!({"r":1.01})),
        ("tags", json!({"ok":"here","bad":[1]})),
        ("researched", json!({"values":["duo","unknown"]})),
    ] {
        assert!(rules.set_global_rule(key, &value).is_err(), "{key}");
        assert_eq!(rules, before, "{key}");
    }
    for key in ["mission", "modeName", "sector", "planetBackground"] {
        rules.set_global_rule(key, &json!(null)).unwrap();
    }
    let live = serialize_live_rules_json(
        "{mission:old,sector:erekir-4,modeName:old,planetBackground:{zoom:1}}",
        &rules,
    );
    let json: serde_json::Value = serde_json::from_str(&live).unwrap();
    assert!(json.get("sector").is_none());
    assert_eq!(parse_wave_rules(&live).details, rules.details);
}
