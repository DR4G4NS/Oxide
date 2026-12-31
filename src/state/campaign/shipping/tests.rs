use super::*;

const LIVE: &str = "serpulo-170";
const WEST: &str = "serpulo-64";
const EAST: &str = "serpulo-100";

fn sectors() -> Campaign {
    let mut c = Campaign {
        active: Some(LIVE.into()),
        ..Default::default()
    };
    for key in [LIVE, WEST, EAST] {
        c.bases.insert(
            key.into(),
            Base {
                archive: Some(1),
                has_core: true,
                capacity: 155,
                ..Default::default()
            },
        );
    }
    c.set_destination(EAST, LIVE).unwrap();
    c.set_destination(LIVE, WEST).unwrap();
    c.bases.get_mut(EAST).unwrap().freight.source(0, 0., 1.875);
    c
}

fn checkpoint(c: &Campaign) -> Campaign {
    let bytes = serde_json::to_vec(c).unwrap();
    let restored: Campaign = serde_json::from_slice(&bytes).unwrap();
    restored.validate().unwrap();
    assert_eq!(restored, *c);
    restored
}

#[test]
fn freight_cold_and_warm_sector_windows_preserve_cooldowns_and_fractional_rates() {
    let mut c = sectors();
    let mut buf = Vec::new();
    for tick in 1..=5_400 {
        if matches!(tick, 116 | 174 | 422 | 561 | 901 | 955 | 1875 | 1935) {
            let destination = if c.active.as_deref() == Some(LIVE) {
                WEST
            } else {
                LIVE
            };
            c.freight().unwrap().depart(true);
            c.active = Some(destination.into());
        }
        if matches!(tick, 733 | 1421) {
            c = checkpoint(&c);
            c.restart_freight(tick == 733);
        }
        if matches!(tick, 122 | 1011 | 1490 | 2313 | 5370) {
            c = checkpoint(&c);
        }
        c.advance(1.);
        let freight = c.freight().unwrap();
        if tick % 31 == 1 {
            freight.core(0, 21);
            freight.produce(0, 9);
            freight.core(1, -7);
            freight.produce(1, 5);
            freight.flows.entry(0).or_default().add(SENT, 15);
            freight.flows.entry(1).or_default().add(SENT, 6);
            freight.receive(0, 19);
            freight.receive(1, 3);
        }
        if tick % 101 == 0 {
            freight.timers[0] = (tick % 32) as f32 / 32.;
        }
        for id in [LIVE, WEST] {
            let freight = &c.bases[id].freight;
            for item in 0..2 {
                for n in freight
                    .rates(item)
                    .into_iter()
                    .chain([freight.timers[item]])
                {
                    buf.extend_from_slice(&n.to_be_bytes());
                }
            }
        }
    }
    assert!(c.bases[LIVE]
        .freight
        .flows
        .values()
        .all(|f| f.fill.is_none()));
    assert_eq!(buf.len(), 108_000 * 4);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(dir).join("freight-rates.bin"), buf).unwrap();
    }
}

#[test]
fn cold_rate_seed_expires_while_partial_samples_and_requests_are_transient() {
    let mut c = sectors();
    let f = c.freight().unwrap();
    f.source(0, 3., 1.);
    f.produce(0, 48);
    f.waiting.push(Request {
        pos: 1,
        generation: 2,
        item: 0,
        retired_priority: None,
        carried: None,
    });
    f.timers[0] = 0.75;
    let mut warm = checkpoint(&c);
    c.restart_freight(false);
    assert_eq!(c.freight().unwrap().timers[0], 0.75);
    assert!(c.freight().unwrap().waiting.is_empty());
    for _ in 0..61 {
        c.advance(1.);
        warm.advance(1.);
    }
    assert_eq!(
        c.freight().unwrap().rates(0),
        [177. / 60., 236. / 60., 0., 0.]
    );
    assert_eq!(warm.freight().unwrap().rates(0), [0., 48. / 60., 0., 0.]);
    for _ in 0..59 * 60 {
        c.advance(1.);
    }
    assert_eq!(c.freight().unwrap().rates(0), [0.; 4]);
    let mut legacy: Freight = serde_json::from_str(r#"{"elapsed":59.5}"#).unwrap();
    legacy.produce(0, 120);
    *c.freight().unwrap() = legacy;
    c.freight_time = 0.;
    c.advance(0.5);
    assert_eq!(c.freight().unwrap().rates(0)[MADE], 0.);
    c.advance(1.);
    assert_eq!(c.freight().unwrap().rates(0)[MADE], 2.);
    assert!(serde_json::from_str::<Freight>(r#"{"elapsed":121}"#)
        .unwrap()
        .validate()
        .is_err());
}

#[test]
fn import_table_is_lazy_and_refreshes_only_on_affected_routes() {
    let mut c = sectors();
    c.freight().unwrap().produce(1, 18);
    c.freight_time = 60.;
    c.advance(1.);
    assert!(c.freight().unwrap().import_rates.is_none());
    assert_eq!(c.imports()[0], 1.875);
    c.set_destination(EAST, WEST).unwrap();
    assert_eq!(c.imports()[0], 0.);
    c.set_destination(EAST, LIVE).unwrap();
    assert_eq!(c.imports()[0], 1.875);
    // A change at the sending base does not reach a running table until
    // its next refresh. Redirecting the active base's own output is unrelated.
    c.bases.get_mut(EAST).unwrap().freight.source(0, 1., 3.5);
    c.set_destination(LIVE, EAST).unwrap();
    assert_eq!(checkpoint(&c).imports()[0], 1.875);
    c.refresh_imports();
    assert_eq!(c.imports()[0], 3.5);
    c.restart_freight(true);
    assert!(c.freight().unwrap().import_rates.is_none());
    c.freight().unwrap().receive(0, 12);
    c.freight_time = 60.;
    c.advance(1.);
    assert_eq!(c.freight().unwrap().import_rates.unwrap()[0], 3.5);
    assert_eq!(c.freight().unwrap().rates(0)[RECEIVED], 0.2);
}

#[test]
fn old_freight_keeps_reported_imports_and_checks_new_rates() {
    let mut c = sectors();
    c.freight().unwrap().receive(0, 120);
    let mut old = serde_json::to_value(&c).unwrap();
    old["bases"][LIVE]["freight"]
        .as_object_mut()
        .unwrap()
        .remove("tracks_imports");
    let mut restored: Campaign = serde_json::from_value(old).unwrap();
    restored.freight_time = 60.;
    restored.advance(1.);
    assert_eq!(restored.freight().unwrap().rates(0)[RECEIVED], 1.875);
    checkpoint(&restored);
    for value in [-1., f32::NAN, f32::INFINITY, f32::MAX] {
        restored.freight().unwrap().import_rates.as_mut().unwrap()[0] = value;
        assert!(restored.validate().is_err());
    }
}
