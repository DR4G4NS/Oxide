use super::*;

fn base(item: usize, amount: i32, under_attack: bool) -> Base {
    let mut value = Base {
        has_core: true,
        waves: under_attack,
        archive: Some(17),
        capacity: 500,
        ..Default::default()
    };
    value.items[item] = amount;
    value
}

#[test]
fn spend_unfrozen_same_planet_first_and_keep_partial_payments_on_reload() {
    let mut c = Campaign {
        active: Some("serpulo-170".into()),
        ..Default::default()
    };
    let live = "serpulo-170";
    c.bases.insert(live.into(), base(0, 7, true));
    c.bases.insert("serpulo-2".into(), base(0, 2, false));
    c.bases.insert("serpulo-3".into(), base(0, 8, false));
    c.bases.insert("serpulo-4".into(), base(0, 400, true));
    c.bases.insert("erekir-10".into(), base(0, 400, false));
    assert!(c.research(live, "router").is_err());
    let done = c.research(live, "conveyor").unwrap();
    assert!(done.finished);
    assert_eq!(done.spent[0], 5);
    assert_eq!(c.bases[live].items[0], 7);
    assert_eq!(c.bases["serpulo-2"].items[0], 1);
    assert_eq!(c.bases["serpulo-3"].items[0], 4);

    let partial = c.research(live, "junction").unwrap();
    assert_eq!(partial.spent[0], 12);
    assert!(!partial.finished);
    assert!(partial.unlocked.is_empty());
    assert_eq!(c.bases[live].items[0], 0);
    assert_eq!(c.bases["serpulo-4"].items[0], 400);
    assert_eq!(c.bases["erekir-10"].items[0], 400);

    let mut c: Campaign = serde_json::from_slice(&serde_json::to_vec(&c).unwrap()).unwrap();
    c.validate().unwrap();
    assert!(c.can_enter("serpulo-64").is_err());
    assert!(!c.has("junction"));
    c.bases.get_mut(live).unwrap().items[0] = 200;
    assert_eq!(c.research(live, "junction").unwrap().spent[0], 88);
    assert!(c.paid.is_empty());
    assert!(c.research(live, "junction").is_err());
    assert!(c.research(live, "router").unwrap().finished);
    assert_eq!(c.bases[live].items[0], 12);
    assert!(c.can_enter("serpulo-64").is_err());
    c.bases.get_mut(live).unwrap().capture();
    assert!(c.automatic().iter().any(|n| n.name == "frozenForest"));
    assert!(c.can_enter("serpulo-64").is_ok());
    assert!(c.visible_research().iter().any(|s| s == "router"));
}

#[test]
fn erekir_needs_production_and_capture_before_second_sector() {
    let mut c = Campaign::default();
    let live = "erekir-10";
    c.can_enter(live).unwrap();
    c.bases.insert(live.into(), base(16, 121, true));
    assert!(c.research(live, "duct").is_err());
    assert_eq!(c.discover(0, 16).unwrap(), "beryllium");
    assert!(c.discover(0, 16).is_none());
    for name in ["duct", "duct-router", "duct-bridge"] {
        assert!(c.research(live, name).unwrap().finished);
    }
    assert_eq!(c.bases[live].items[16], 0);
    assert!(c.can_enter("erekir-88").is_err());
    let b = c.bases.get_mut(live).unwrap();
    b.capture();
    b.capture();
    assert_eq!(b.captures, 1);
    b.lose();
    b.lose();
    assert_eq!(b.losses, 1);
    c.automatic();
    assert!(c.can_enter("erekir-88").is_err());
    let b = c.bases.get_mut(live).unwrap();
    b.has_core = true;
    b.attack = true;
    b.capture();
    assert_eq!(b.captures, 2);
    c.automatic();
    assert!(c.can_enter("erekir-88").is_ok());
}

#[test]
fn sector_storage_preserves_legacy_balances_and_rejects_impossible_excess() {
    let mut c = Campaign::default();
    let id = "serpulo-170";
    c.bases.insert(id.into(), base(0, 200, false));
    let plain = serde_json::to_string(&c).unwrap();
    assert!(!plain.contains("overflow"));
    let restored: Campaign = serde_json::from_str(&plain).unwrap();
    assert_eq!(restored, c);
    for (stored, excess) in [(170, 1), (500, -1), (500, i32::MAX)] {
        let b = c.bases.get_mut(id).unwrap();
        b.items[0] = stored;
        b.overflow[0] = excess;
        assert!(c.validate().is_err());
    }
    let b = c.bases.get_mut(id).unwrap();
    b.update_storage(500, &[900, 40]);
    assert_eq!(b.on_return(800)[0], 800);
    assert_eq!(b.on_return(1000)[0], 900);
    b.lose();
    assert_eq!(b.stock(), Stock::default());
    c.validate().unwrap();
}

#[test]
fn reject_invalid_checkpoint_sectors_balances_and_payments() {
    let mut c = Campaign::default();
    c.validate().unwrap();
    assert!(c.empty());
    c.bases.insert("../erekir-10".into(), base(0, 12, false));
    assert!(c.validate().is_err());
    c.bases.clear();
    let id = "serpulo-170";
    c.bases.insert(id.into(), base(0, 21, true));
    c.bases.insert("erekir-10".into(), base(0, 21, false));
    for dest in ["erekir-10", "serpulo-64", id, "serpulo--1"] {
        assert!(c.set_destination(id, dest).is_err());
    }
    c.bases.insert("serpulo-64".into(), base(0, 0, false));
    c.set_destination(id, "serpulo-64").unwrap();
    c.validate().unwrap();
    c.bases.get_mut(id).unwrap().items[0] = 501;
    assert!(c.validate().is_err());
    c.bases.get_mut(id).unwrap().update_storage(100, &[42]);
    c.validate().unwrap();
    let mut amount = Stock::default();
    amount[0] = 6;
    c.paid.insert("serpulo/conveyor".into(), amount);
    assert!(c.validate().is_err());
}

#[test]
fn campaign_statistics_are_optional_but_must_reference_known_content() {
    let legacy: Campaign = serde_json::from_str(r#"{"turn_time":17.5}"#).unwrap();
    legacy.validate().unwrap();
    assert!(legacy.statistics.is_empty());
    assert!(serde_json::to_value(&legacy)
        .unwrap()
        .get("statistics")
        .is_none());

    for record in [
        r#"{"sun":{"waves_lasted":1}}"#,
        r#"{"serpulo":{"buildings_built":{"-1":1}}}"#,
        r#"{"erekir":{"enemy_buildings_destroyed":{"32767":1}}}"#,
        r#"{"serpulo":{"units_produced":{"-1":3}}}"#,
        r#"{"erekir":{"units_destroyed":{"32767":3}}}"#,
    ] {
        let data = format!(r#"{{"statistics":{record}}}"#);
        let c: Campaign = serde_json::from_str(&data).unwrap();
        assert!(c.validate().is_err(), "accepted {record}");
    }
}
