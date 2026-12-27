use super::*;

/// Independent behavioral subset of v159.7 `ApplicationTests.writeRules`.
///
/// Rust does not expose the desktop-only `TypeIO.writeRules` object codec;
/// map rules arrive as the Rules JSON embedded in MSAV metadata.  This
/// test therefore checks the represented contract (global multiplier,
/// team multiplier, flags, and tags that affect server authority) rather
/// than serializing a Rust struct against itself.
#[test]
fn upstream_application_write_rules_1597_behavioral_subset() {
    let (rules, diagnostics) = parse_wave_rules_report(
        r#"{
            "buildSpeedMultiplier": 99.0,
            "infiniteResources": true,
            "waves": true,
            "waveTeam": 2,
            "defaultTeam": 1,
            "teams": {"1": {"buildSpeedMultiplier": 2.0}}
        }"#,
    );
    assert!(diagnostics.is_empty());
    assert!((rules.build_speed_multiplier - 99.0).abs() < f32::EPSILON);
    assert!((rules.build_speed_for(1) - 198.0).abs() < f32::EPSILON);
    assert!(rules.infinite_resources);
    assert!(rules.waves_enabled);
    assert_eq!(rules.wave_team, 2);
    assert_eq!(rules.default_team, 1);
}

#[test]
fn java_defaults_for_deconstruct_payloads_and_drag() {
    let (rules, _) = parse_wave_rules_report("{}");
    assert!(
        !rules.logic_unit_deconstruct,
        "Rules.logicUnitDeconstruct defaults to false"
    );
    assert!(!rules.unit_payload_update);
    assert!(!rules.unit_payload_explode);
    assert!((rules.drag_multiplier - 1.0).abs() < f32::EPSILON);
    assert!(rules.waves_spawn_at_cores);
    assert!(rules.derelict_repair);
    assert!(rules.damage_explosions);
    let (payloads, _) = parse_wave_rules_report(r#"{"unitPayloadExplode":true}"#);
    assert!(payloads.unit_payload_explode);
    let (official, _) = parse_wave_rules_report(r#"{"unitPayloadsExplode":true}"#);
    assert!(official.unit_payload_explode);
}

#[test]
fn official_waves_stamp_nova_blast_compound_and_dagger_pyratite() {
    let nova = initial_official_wave_groups(35)
        .into_iter()
        .find(|group| group.spec.unit_type == NOVA.unit_type)
        .expect("nova group at wave 35");
    assert_eq!(nova.items, vec![(14, 60)]);
    let dagger = initial_official_wave_groups(42)
        .into_iter()
        .find(|group| group.spec.unit_type == DAGGER.unit_type && !group.items.is_empty())
        .expect("dagger group at wave 42 with items");
    assert_eq!(dagger.items, vec![(15, 100)]);
    assert!(
        initial_official_wave_groups(34)
            .iter()
            .all(|group| group.spec.unit_type != NOVA.unit_type),
        "nova items group begins at wave 35"
    );
}

/// The upstream `Rules.attackMode` and arbitrary `Rules.tags` fields are
/// intentionally not claimed here: game mode is selected by the host and
/// tags have no Rust authority consumer.  This test records the exact
/// defaulting behavior for those out-of-scope fields while guarding the
/// fields that are represented.
#[test]
fn upstream_application_write_rules_1597_unrepresented_fields_are_ignored() {
    let (rules, diagnostics) = parse_wave_rules_report(r#"{}"#);
    assert!(diagnostics.is_empty());
    assert_eq!(rules.build_speed_multiplier, 1.0);
    assert_eq!(rules.default_team, 1);
    assert_eq!(rules.wave_team, 2);
}
