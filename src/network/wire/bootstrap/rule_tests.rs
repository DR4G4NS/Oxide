use super::*;
use serde_json::{json, Value};

mod sizes;
mod teams;

#[test]
fn stock_map_names_resolve_the_same_bytes_with_or_without_the_extension() {
    let mut paths = vec![PathBuf::from("third_party/mindustry-maps/archipelago.msav")];
    if let Some(root) = std::env::var_os("OXIDE_CATALOG_FIXTURES") {
        for name in ["shattered", "fortress"] {
            paths.push(Path::new(&root).join(format!("{name}.msav")));
        }
    }
    for path in paths {
        let expected = std::fs::read(&path).unwrap();
        for candidate in [path.clone(), path.with_extension("")] {
            let (source, name) = resolve_host_map(candidate.to_str().unwrap()).unwrap();
            let HostMapSource::Msav(data) = source else {
                panic!("unexpected embedded template")
            };
            assert_eq!(name, path.file_stem().unwrap().to_str().unwrap());
            assert_eq!(data, expected);
        }
    }
}

fn sample(field: &Value) -> Value {
    let key = field["name"].as_str().unwrap();
    let kind = field["type"].as_str().unwrap();
    match key {
        "ambientMusic" | "darkMusic" => json!(["game1", "game2"]),
        "attributes" => json!({"heat":0.75,"sand":0.25}),
        "bannedBlocks" | "revealedBlocks" => json!(["copper-wall"]),
        "bannedUnits" => json!(["flare"]),
        "blockLimits" => json!({"duo":7}),
        "loadout" => json!([{"item":"lead","amount":13}]),
        "objectiveFlags" => json!({"values":["start"]}),
        "objectives" => json!([{"class":"Flag","parents":[],"flag":"launch"}]),
        "planet" => json!("erekir"),
        "planetBackground" => json!({"planet":"erekir","camPos":{"x":1.5,"y":-2.0,"z":1.25},
            "otherCamPos":{"x":0.25,"z":1.0},"drawSkybox":false,"drawUi":true,"zoom":2.5}),
        "researched" => json!({"values":["duo","dagger"]}),
        "sector" => json!("serpulo-271"),
        "spawns" => json!([{"type":"mace","begin":2,"spacing":4,"amount":3}]),
        "tags" => json!({"world":"sector 5","notes":"Oro, plata y cobre"}),
        "teams" => json!({"3":{"buildSpeedMultiplier":1.5,"infiniteResources":true}}),
        "weather" => json!([{"weather":"rain","intensity":0.5,"cooldown":48}]),
        "waveTeam" => json!(4),
        "defaultTeam" => json!(3),
        "reactorExplosions" | "logicUnitBuild" => json!(true),
        _ => match kind {
            "boolean" => json!(field["default"] != "true"),
            "float" => json!(2.75),
            "int" => json!(17),
            "Color" => json!("13a7b3ef"),
            "String" => json!("Misión Ω"),
            _ => panic!("missing rule sample for {key} ({kind})"),
        },
    }
}

fn hosted(raw: &str, mode: GameMode) -> WaveRules {
    let (result, errors) = hosted_map_rules(MapRuleSource::parse(raw), mode);
    assert!(errors.is_empty(), "{raw} {errors:?}");
    result
}

#[test]
fn manifest_rules_survive_map_set_rules_and_checkpoint() {
    let manifests = [
        include_str!("../../../../compat/160.9/rules.json"),
        include_str!("../../../../compat/160.5/rules.json"),
    ]
    .map(|s| serde_json::from_str::<Value>(s).unwrap()["rules"].clone());
    assert_eq!(manifests[0], manifests[1], "review profile-specific rules");
    let fields = manifests[0].as_array().unwrap();
    assert_eq!(fields.len(), 118);
    let mut fixture = Vec::new();
    fixture
        .write_utf(include_str!("../../../game/planets.tsv"))
        .unwrap();
    let modes = [
        GameMode::Survival,
        GameMode::Sandbox,
        GameMode::Attack,
        GameMode::Pvp,
        GameMode::Editor,
    ];
    let mut seen = HashSet::new();
    let base = json!({"spawns":[{"type":"dagger","amount":2}],"env":16});
    for (index, field) in fields.iter().enumerate() {
        let key = field["name"].as_str().unwrap();
        assert!(seen.insert(key));
        let value = sample(field);
        let mode = modes[index % modes.len()];
        let mut map = base.clone();
        map[key] = value.clone();
        let map = map.to_string();
        let fresh = hosted(&map, mode);
        fixture.write_utf(key).unwrap();
        fixture.write_utf(&map).unwrap();
        fixture
            .write_utf(&serialize_live_rules_json(&map, &fresh))
            .unwrap();

        let mut rules = hosted(&base.to_string(), mode);
        rules
            .set_global_rule(key, &value)
            .unwrap_or_else(|e| panic!("{key}: {e}"));
        let patch = json!({(key):value});
        let raw = serialize_live_rules_json(&base.to_string(), &rules);
        let frame = crate::network::wire::encode_set_rules_frame(&raw).unwrap();
        let payload = crate::network::codec::read_tcp_packet(frame.as_slice()).unwrap();
        assert_eq!(payload[0], SET_RULES_PACKET_ID, "{key}");
        assert_eq!(&payload[5..], raw.as_bytes(), "{key}");
        fixture.write_utf(&base.to_string()).unwrap();
        fixture.write_utf(&patch.to_string()).unwrap();
        fixture.extend(frame);
        let loaded = parse_wave_rules(&raw);
        let after = serialize_live_rules_json(&base.to_string(), &loaded);
        assert_eq!(
            serde_json::from_str::<Value>(&raw).unwrap(),
            serde_json::from_str::<Value>(&after).unwrap(),
            "{key}"
        );
        fixture.write_utf(&after).unwrap();
        fixture
            .write_utf(&format!("{:?}", loaded.effective_mode()).to_ascii_lowercase())
            .unwrap();
    }
    // The host preset applies after native building registration. An
    // omitted flag in editor mode exercises both values on the same map.
    for mode in modes {
        for editor in [None, Some(false), Some(true)] {
            let mut map = base.clone();
            let mut arc = "{spawns:[{type:dagger,amount:2}],env:16".to_owned();
            if let Some(value) = editor {
                map["editor"] = json!(value);
                arc.push_str(&format!(",editor:{value}"));
            }
            arc.push('}');
            for raw in [map.to_string(), arc] {
                let source = MapRuleSource::parse(&raw);
                let registered = source.loaded_in_editor();
                assert_eq!(registered, editor.unwrap_or_default());
                let (rules, warnings) = hosted_map_rules(source, mode);
                assert!(warnings.is_empty(), "{warnings:?}");
                assert_eq!(rules.editor, editor.unwrap_or(mode == GameMode::Editor));
                fixture.write_utf(&raw).unwrap();
                fixture.write_bool(registered).unwrap();
                fixture
                    .write_utf(&serialize_live_rules_json(&raw, &rules))
                    .unwrap();
            }
        }
    }
    if let Some(path) = std::env::var_os("OXIDE_RULE_FIXTURES") {
        std::fs::write(PathBuf::from(path).join("rules.bin"), fixture).unwrap();
    }
}

#[test]
fn scorching_map_defaults_are_separate_from_live_planet_changes() {
    for (raw, expected) in [
        ("{env:16}", "erekir"),
        ("{planet:serpulo,env:16}", "erekir"),
        ("{planet:null,env:16}", "serpulo"),
        ("{planet:sun,env:16}", "sun"),
    ] {
        let mut rules = hosted(raw, GameMode::Survival);
        assert_eq!(rules.planet, expected);
        rules.set_global_rule("planet", &json!("serpulo")).unwrap();
        assert_eq!(
            parse_wave_rules(&serialize_live_rules_json(raw, &rules)).planet,
            "serpulo"
        );
    }
}
