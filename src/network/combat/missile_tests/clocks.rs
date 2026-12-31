//! Non-integral steps expose rounding differences between accumulating
//! the age and repeatedly subtracting from a lifetime. Check the native
//! unit body as well as what each player receives in a sync record.
use super::*;
use crate::{
    compat_target::SimulationVersion,
    engine::{
        msav_roundtrip::{load_msav_world_for, save_msav_world},
        save_io::write_unit_entity_body,
    },
    network::{units::timed::MissileClock, wire::persistence::tile_tests::restarted},
};
use std::sync::Arc;

#[test]
fn fractional_missile_flights_resume_native_and_json_clocks() {
    let (mut base, _) = test_world();
    base.floors.fill(33);
    let map = save_msav_world(&base).unwrap();
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut ticks = 0;
        let mut samples = 0;
        for bullet in [92, 104, 106, 186, 189, 192, 194] {
            // Unguided, live shooter with JSON, native reload and an
            // imported instance with non-default timer fields, respectively.
            for mode in 0..4 {
                let mut w = load_msav_world_for(&map, "clock", version).unwrap();
                let owner = spawn_unit_world(&w, 45, 2, 64., 64., 0.).unwrap();
                let id = spawn_launcher_unit(
                    &w,
                    bullet,
                    2,
                    (mode != 0).then_some(owner),
                    None,
                    128.,
                    128.,
                    27.,
                )
                .unwrap();
                let kind = w.enemies.get(&id).unwrap().unit_type;
                let (life, mut age) = if mode == 3 {
                    let clock = MissileClock::new(62.375, 6.13);
                    let mut unit = w.enemies.get_mut(&id).unwrap();
                    unit.missile_time = clock.remaining();
                    unit.missile_clock = Some(clock);
                    (clock.lifetime, clock.age)
                } else {
                    (unit_missile_spec(kind).unwrap().lifetime, 0.)
                };
                data.write_s(bullet).unwrap();
                data.write_s(kind).unwrap();
                data.write_i(id).unwrap();
                data.write_b(mode).unwrap();
                let mut now = 240f64;
                for step in 1..=450 {
                    let dt = if step % 2 == 1 { 1.2f32 } else { 1.8 };
                    let aim = if step < 15 { (250., 45.) } else { (78., 264.) };
                    w.weapon_aims.insert((false, owner), aim);
                    now += f64::from(dt);
                    *w.game_state.simulation_time.write() = now as f32;
                    age += dt;
                    ticks += 1;
                    assert!(simulate_missile_units(&w, &NOOP, dt));
                    let body = w.enemies.get(&id).map(|u| u.value().clone());
                    data.write_bool(body.is_some()).unwrap();
                    assert_eq!(body.is_some(), age < life, "{kind}/{mode} step {step}");
                    let Some(unit) = body else { break };
                    let clock = unit.timed_kill();
                    assert_eq!(clock.age, age, "{kind}/{mode} step {step}");
                    assert_eq!(clock.lifetime, life);
                    for f in [
                        unit.x,
                        unit.y,
                        unit.velocity_x,
                        unit.velocity_y,
                        unit.rotation,
                        clock.age,
                        clock.lifetime,
                    ] {
                        data.write_f(f).unwrap();
                    }
                    if matches!(step, 1 | 7 | 11 | 19 | 27 | 33 | 74 | 143 | 215) {
                        samples += 1;
                        let native = write_unit_entity_body(&unit, 39, Some(&w)).unwrap();
                        data.write_s(native.len() as i16).unwrap();
                        data.extend(native);
                        sync_record(&w, id, &mut data);
                    }
                    if matches!(step, 7 | 19 | 27) && mode != 0 {
                        let json = mode == 1 || (mode == 3 && step != 19);
                        w = if json {
                            Arc::new(restarted(&w, "clock", &map))
                        } else {
                            load_msav_world_for(&save_msav_world(&w).unwrap(), "clock", version)
                                .unwrap()
                        };
                        let restored = w.enemies.get(&id).unwrap();
                        assert_eq!(restored.timed_kill().age, age);
                        assert_eq!(restored.timed_kill().lifetime, life);
                        assert_eq!(
                            restored.timed_kill().scan_time,
                            if json { clock.scan_time } else { None }
                        );
                        let retained = mode == 1 || (mode == 3 && step < 19);
                        assert_eq!(restored.missile_shooter, retained.then_some(owner));
                    }
                }
                assert!(!w.enemies.contains_key(&id));
            }
        }
        assert_eq!((ticks, samples), (3227, 192), "{version:?}");
        if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("clock-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}

#[test]
fn legacy_missile_countdowns_load_without_an_elapsed_clock() {
    let (mut w, _) = test_world();
    w.floors.fill(33);
    let source = save_msav_world(&w).unwrap();
    let w = load_msav_world_for(&source, "clock", SimulationVersion::Current).unwrap();
    let id = spawn_launcher_unit(&w, 92, 2, None, None, 128., 128., 27.).unwrap();
    let mut old = w.enemies.get(&id).unwrap().value().clone();
    let life = unit_missile_spec(old.unit_type).unwrap().lifetime;
    assert!(old.missile_clock.is_none());
    let mut json = serde_json::to_value(&old).unwrap();
    assert!(json.get("missile_clock").is_none());
    json.as_object_mut().unwrap().remove("missile_time");
    let fresh: crate::network::world::EnemyUnit = serde_json::from_value(json).unwrap();
    assert_eq!(fresh.timed_kill().age, 0.);
    assert_eq!(fresh.timed_kill().lifetime, life);

    old.missile_time = 2.5;
    old.missile_retarget = 2.;
    *w.game_state.simulation_time.write() = 240.;
    w.enemies.insert(id, old);
    let restored = restarted(&w, "legacy clock", &source);
    assert_eq!(
        restored.enemies.get(&id).unwrap().timed_kill().age,
        life - 2.5
    );
    restored.game_state.simulation_time.advance(1.25);
    assert!(simulate_missile_units(&restored, &NOOP, 1.25));
    {
        let unit = restored.enemies.get(&id).unwrap();
        assert_eq!(unit.missile_time, 1.25);
        assert_eq!(unit.missile_retarget, 0.75);
        assert_eq!(unit.timed_kill().scan_time, Some(238.));
        assert_eq!(unit.missile_clock.unwrap().age, life - 1.25);
    }
    restored.game_state.simulation_time.advance(1.25);
    assert!(simulate_missile_units(&restored, &NOOP, 1.25));
    assert!(!restored.enemies.contains_key(&id));
}

#[test]
fn checkpoint_rejects_invalid_missile_clocks_inside_or_outside_a_carrier() {
    use crate::network::world::CarriedPayload;
    let (mut w, _) = test_world();
    w.floors.fill(33);
    let source = save_msav_world(&w).unwrap();
    let w = load_msav_world_for(&source, "clock", SimulationVersion::Current).unwrap();
    let carrier = spawn_unit_world(&w, 24, 2, 128., 128., 0.).unwrap();
    let id = spawn_launcher_unit(&w, 92, 2, None, None, 128., 128., 27.).unwrap();
    let mut missile = w.enemies.remove(&id).unwrap().1;
    let mut valid = missile.clone();
    valid.missile_clock = Some(MissileClock::new(17., 4.));
    valid.missile_time = 13.;
    assert!(valid.valid_missile_clock());
    for (lifetime, age, left) in [
        (17., -1., 18.),
        (17., 18., -1.),
        (17., 4., 12.),
        (-1., 0., -1.),
        (f32::INFINITY, 0., f32::INFINITY),
        (17., f32::NAN, 0.),
    ] {
        missile.missile_time = left;
        missile.missile_clock = Some(MissileClock::new(lifetime, age));
        assert!(!missile.valid_missile_clock());
    }
    let mut invalid_scan = valid.clone();
    invalid_scan.missile_clock.as_mut().unwrap().scan_time = Some(f32::INFINITY);
    assert!(!invalid_scan.valid_missile_clock());
    let mut wrong_type = valid.clone();
    wrong_type.entity_class = 3;
    assert!(!wrong_type.valid_missile_clock());
    wrong_type.entity_class = 39;
    wrong_type.unit_type = 24;
    assert!(!wrong_type.valid_missile_clock());

    // A clock inconsistent with the old countdown cannot load, even as cargo.
    w.enemies.insert(id, valid.clone());
    let ok = restarted(&w, "valid clock", &source);
    assert_eq!(ok.enemies.get(&id).unwrap().timed_kill().age, 4.);
    w.enemies.get_mut(&id).unwrap().missile_time = 12.;
    // The successful restart helper requires all units to survive.
    // Inspect the loader directly when the expected outcome is rejection.
    let accepted = || {
        use crate::network::wire::persistence::{load_tiles, tile_tests::checkpoint};
        let path = checkpoint(&w);
        let loaded = load_tiles(&path, Some((w.width, w.height)));
        std::fs::remove_file(path).unwrap();
        loaded.map(|state| state.enemies.into_iter().map(|u| u.id).collect::<Vec<_>>())
    };
    assert_eq!(accepted().unwrap(), [carrier]);

    let invalid = w.enemies.remove(&id).unwrap().1;
    w.enemies
        .get_mut(&carrier)
        .unwrap()
        .payloads
        .push(CarriedPayload::Unit(valid));
    let ok = restarted(&w, "nested clock", &source);
    assert_eq!(ok.enemies.get(&carrier).unwrap().payloads.len(), 1);
    w.enemies.get_mut(&carrier).unwrap().payloads[0] = CarriedPayload::Unit(invalid);
    // The Oct is in the contact layer. Reject the entire inconsistent
    // checkpoint when dropping its invalid subtree would leave a stale ID.
    let err = accepted().unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(err.to_string(), "invalid contact checkpoint");
}
