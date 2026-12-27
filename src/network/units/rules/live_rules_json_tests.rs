use super::*;

#[test]
fn loadout_uses_vanilla_item_stack_arrays_including_explicit_empty() {
    for (map, expected) in [
        ("{}", vec![(0, 100)]),
        ("{loadout:[]}", vec![]),
        (
            "{loadout:[{item:lead,amount:50},{item:surge-alloy,amount:7}]}",
            vec![(1, 50), (12, 7)],
        ),
        (
            r#"{"loadout":"copper-20/surge-alloy-7"}"#,
            vec![(0, 20), (12, 7)],
        ),
    ] {
        let rules = parse_wave_rules(map);
        assert_eq!(rules.loadout, expected, "{map}");
        let live = serialize_live_rules_json(map, &rules);
        let value: serde_json::Value = serde_json::from_str(&live).unwrap();
        assert!(value["loadout"].is_array(), "{live}");
        assert_eq!(parse_wave_rules(&live).loadout, expected);
    }
    let mut rules = parse_wave_rules("{}");
    rules.loadout.clear();
    assert!(parse_wave_rules(&serialize_live_rules_json("{}", &rules))
        .loadout
        .is_empty());
}

#[test]
fn r01_preserves_uninterpreted_keys_and_writes_live_interpreted_fields() {
    // ASTRA R01: join/SetRules/save share one document. Custom spawns and
    // unknown TeamRule keys survive; a live setrule is visible.
    let map = "{alwaysPlayMusic:true,spawns:[{type:dagger,begin:0,end:2,unitAmount:3,items:{item:pyratite,amount:7}}],waveSpacing:3600,waitEnemies:false,winWave:40,defaultTeam:1,waveTeam:2,unitCap:8,unitCapVariable:true,unitBuildSpeedMultiplier:1,teams:{1:{rtsAi:true,unitDamageMultiplier:2,customHint:true}}}";
    let mut rules = parse_wave_rules(map);
    rules.wait_enemies = true;
    rules.unit_cap = 20;
    rules
        .team_rules
        .entry(1)
        .or_default()
        .unit_health_multiplier = 3.0;
    let live = serialize_live_rules_json(map, &rules);
    assert!(
        live.contains("alwaysPlayMusic"),
        "uninterpreted map key kept: {live}"
    );
    assert!(
        live.contains("customHint"),
        "unknown TeamRule field kept: {live}"
    );
    assert!(
        live.contains("pyratite"),
        "spawn group items object kept: {live}"
    );
    let parsed = parse_wave_rules(&live);
    assert!(parsed.wait_enemies, "live waitEnemies");
    assert_eq!(parsed.unit_cap, 20);
    assert_eq!(parsed.win_wave, 40);
    assert_eq!(parsed.wave_spacing, 3600.0);
    assert_eq!(parsed.default_team, 1);
    assert_eq!(parsed.wave_team, 2);
    assert!(parsed.unit_cap_variable);
    assert_eq!(parsed.spawn_groups.len(), 1, "custom spawns preserved");
    assert_eq!(parsed.team_rule(1).unit_health_multiplier, 3.0);
    assert_eq!(parsed.team_rule(1).unit_damage_multiplier, 2.0);
    assert!(parsed.team_rule(1).rts_ai);
}

#[test]
fn r01_does_not_replace_a_team_object_with_a_partial_rule() {
    let map = "{teams:{1:{unitDamageMultiplier:2,buildAi:true,mystery:1}}}";
    let mut rules = parse_wave_rules(map);
    rules.team_rules.entry(1).or_default().unit_cost_multiplier = 4.0;
    let live = serialize_live_rules_json(map, &rules);
    let value: serde_json::Value = serde_json::from_str(&live).unwrap();
    assert_eq!(value["teams"]["1"]["mystery"], 1);
    assert_eq!(value["teams"]["1"]["buildAi"], true);
    assert_eq!(value["teams"]["1"]["unitCostMultiplier"], 4.0);
    assert_eq!(value["teams"]["1"]["unitDamageMultiplier"], 2.0);
}

#[test]
fn w04_parses_item_object_team_payloads_legacy_type_and_max_zero() {
    let parsed = parse_wave_rules(
        "{spawns:[{type:draug,items:{item:pyratite,amount:7},team:5,payloads:[dagger],max:0,effect:8}]}",
    );
    assert_eq!(parsed.spawn_groups.len(), 1);
    let group = &parsed.spawn_groups[0];
    assert_eq!(group.unit_type, 20, "draug remaps to mono");
    assert_eq!(group.items, vec![(15, 7)]);
    assert_eq!(group.team, Some(5));
    assert_eq!(group.payloads, vec![0]);
    assert_eq!(group.max, 0);
    assert_eq!(group.effect, 16, "historical effect 8 is boss");
    assert_eq!(map_spawn_group_amount(0, group), 0);
    let omitted = parse_wave_rules("{spawns:[{begin:0}]}");
    assert_eq!(
        omitted.spawn_groups[0].unit_type, 0,
        "missing type is dagger"
    );
}
