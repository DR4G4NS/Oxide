use super::*;

#[test]
fn overwrites_existing_bare_arc_key_in_place() {
    let patched = patch_rules_json(
        "{alwaysPlayMusic:true,infiniteResources:false,waveSpacing:7200.0}",
        &[("infiniteResources", "true".into())],
    );
    assert_eq!(
        patched,
        "{alwaysPlayMusic:true,infiniteResources:true,waveSpacing:7200.0}"
    );
    assert!(parse_wave_rules(&patched).infinite_resources);
}

#[test]
fn inserts_absent_key_and_handles_the_empty_object() {
    let patched = patch_rules_json("{waves:true}", &[("infiniteResources", "true".into())]);
    assert_eq!(patched, "{\"infiniteResources\":true,waves:true}");
    assert!(parse_wave_rules(&patched).infinite_resources);
    assert_eq!(
        patch_rules_json("{}", &[("attackMode", "true".into())]),
        "{\"attackMode\":true}"
    );
    assert_eq!(
        patch_rules_json("", &[("attackMode", "true".into())]),
        "{\"attackMode\":true}"
    );
}

#[test]
fn never_touches_nested_team_rules_or_spawn_groups() {
    // `teams:{1:{infiniteResources:...}}` is a TeamRule, not the global
    // flag; spawn groups must survive byte for byte.
    let source = "{spawns:[{type:dagger,effect:sapped,end:1}],teams:{1:{infiniteResources:false}},infiniteResources:false}";
    let patched = patch_rules_json(source, &[("infiniteResources", "true".into())]);
    assert_eq!(
        patched,
        "{spawns:[{type:dagger,effect:sapped,end:1}],teams:{1:{infiniteResources:false}},infiniteResources:true}"
    );
    let rules = parse_wave_rules(&patched);
    assert!(rules.infinite_resources, "global flag patched");
    assert_eq!(rules.spawn_groups.len(), 1, "spawn group preserved");
    assert!(
        !rules.team_rule(1).infinite_resources,
        "nested TeamRule untouched"
    );
}

#[test]
fn quoted_keys_and_string_values_that_look_like_keys_are_safe() {
    let patched = patch_rules_json(
        "{\"tags\":\"infiniteResources\",\"waveTimer\":true}",
        &[("waveTimer", "false".into())],
    );
    assert_eq!(
        patched,
        "{\"tags\":\"infiniteResources\",\"waveTimer\":false}"
    );
    assert!(!parse_wave_rules(&patched).wave_timer);
}

#[test]
fn applies_every_override_in_one_pass() {
    let patched = patch_rules_json(
        "{waveSpacing:7200.0,waveTimer:true}",
        &[
            ("waveTimer", "false".into()),
            ("waveSpacing", "120".into()),
            ("attackMode", "true".into()),
        ],
    );
    let rules = parse_wave_rules(&patched);
    assert!(!rules.wave_timer);
    assert_eq!(rules.wave_spacing, 120.0);
    assert!(rules.attack_mode);
}
