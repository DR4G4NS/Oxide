use super::erekir_test_world;
use crate::{
    engine::{
        arc_rand::ArcRand,
        msav_roundtrip::{apply_msav_entities, save_msav_world},
    },
    game::weather::get,
    network::{
        codec::{read_tcp_packet, Writes},
        economy::attributes::ambient,
        simulation::weather::{advance, play, schedule, set},
        units::{
            rules::{parse_wave_rules, serialize_live_rules_json},
            StatusContainer,
        },
        wire::{
            encode::encode_enemy_entity_snapshots,
            persistence::{apply_loaded_wave_rules, load_tiles, snapshot_persisted_world},
            weather::{restore_checkpoint, restore_entity, write_chunk, write_sync},
        },
        world::{DynamicWorld, EnemyUnit},
    },
};
use std::{io::Write, sync::atomic::Ordering};

mod surfaces;
mod turns;

fn event(id: i16, mode: usize) -> String {
    let name = get(id).unwrap().name;
    let (cooldown, min, max, strength, always) = match mode {
        0 => (5., 345., 450., 0.74, false),
        1 => (800., 240., 350., 0.375, true),
        4 => (-1., 1200., 1400., 1.8, false),
        5 => (-0.5, 17., 17., -0.5, false),
        6 => (0., 410., 420., 0.025, false),
        _ => return "{}".to_string(),
    };
    serde_json::json!({"weather":[{"weather":name,"minFrequency":900,"maxFrequency":960,
        "cooldown":cooldown,"minDuration":min,"maxDuration":max,
        "intensity":strength,"always":always}]})
    .to_string()
}

fn unit(id: i32, kind: i16, elevation: f32) -> EnemyUnit {
    EnemyUnit {
        id,
        unit_type: kind,
        elevation,
        team: 1,
        status_effect: -1,
        x: 128.,
        y: 128.,
        health: 100.,
        ..Default::default()
    }
}

#[test]
fn weather_schedule_logic_sensors_wind_opacity_and_native_bodies() {
    let mut trace = vec![];
    let mut counts = [0; 6];
    let targets = [
        (0, 0.),
        (0, 0.0005),
        (0, 0.001),
        (0, 0.089),
        (0, 0.09),
        (12, 1.),
        (29, 0.),
    ];
    for id in 0..6i16 {
        for mode in 0..7 {
            counts[0] += 1;
            let mut w = erekir_test_world();
            let mut json = event(id, mode);
            if mode == 6 {
                // Two stock Serpulo maps include this obsolete entry.
                json = json.replace("[{", "[{\"weather\":null},{");
            }
            *w.wave_rules.get_mut() = parse_wave_rules(&json);
            let seed = 246801i64 + i64::from(id) * 7 + mode as i64;
            w.game_state.extras.destruction.lock().rand = ArcRand::new(seed);
            trace.write_s(id).unwrap();
            trace.write_b(mode as u8).unwrap();
            trace.write_l(seed).unwrap();
            trace.write_typeio_string(Some(&json)).unwrap();
            trace.write_b(targets.len() as u8).unwrap();
            for (index, &(kind, h)) in targets.iter().enumerate() {
                let key = 200 + index as i32;
                w.enemies.insert(key, unit(key, kind, h));
                trace.write_s(kind).unwrap();
                trace.write_f(h).unwrap();
            }
            for tick in 1..=520 {
                counts[1] += 1;
                let dt = if mode == 6 {
                    [0.4, 0.4001, 0.125, 1.25, 1., 2., 3.][tick % 7]
                } else {
                    1.0
                };
                trace.write_f(dt).unwrap();
                let control = match (mode, tick) {
                    (2, 1..=247) | (3, 1) => 1,
                    (2, 248) | (3, 10) | (4, 140) => 0,
                    _ => 2,
                };
                trace.write_b(control).unwrap();
                for mut u in w.enemies.iter_mut() {
                    u.clear_statuses();
                }
                schedule(&w, dt);
                if control < 2 {
                    set(&w, id, control == 1);
                }
                let calls = w.game_state.extras.take_calls();
                assert!(calls.len() <= 1);
                trace.write_b(calls.len() as u8).unwrap();
                for frame in calls {
                    let packet = read_tcp_packet(frame.as_slice()).unwrap();
                    assert_eq!(
                        packet[0],
                        crate::network::protocol::CREATE_WEATHER_PACKET_ID
                    );
                    assert_eq!(packet.len(), 19);
                    trace.write_all(&packet[1..]).unwrap();
                    counts[2] += 1;
                }
                let (s0, s1) = w.game_state.extras.destruction.lock().rand.state();
                trace.write_l(s0 as i64).unwrap();
                trace.write_l(s1 as i64).unwrap();
                for attr in [1, 2, 4] {
                    trace.write_f(ambient(&w, attr)).unwrap();
                }
                let schedules = w.wave_rules.read();
                trace.write_b(schedules.weather.len() as u8).unwrap();
                if let Some(rule) = schedules.weather.first() {
                    trace.write_f(rule.cooldown).unwrap();
                }
                drop(schedules);
                advance(&w, dt);
                let state = w.game_state.extras.weather.read();
                let current = state.entries.first();
                trace.write_b(u8::from(current.is_some())).unwrap();
                if let Some(entry) = current {
                    assert!(entry.valid());
                    write_sync(&mut trace, entry).unwrap();
                    counts[3] += 1;
                    let save = matches!(tick, 7 | 17 | 100 | 235 | 280 | 355 | 472 | 520);
                    trace.write_b(u8::from(save)).unwrap();
                    if save {
                        write_chunk(&mut trace, entry).unwrap();
                        counts[4] += 1;
                    }
                }
                drop(state);
                for j in 0..targets.len() {
                    let u = w.enemies.get(&(200 + j as i32)).unwrap();
                    trace.write_f(u.velocity_x).unwrap();
                    trace.write_f(u.velocity_y).unwrap();
                    for effect in [6, 11] {
                        let time = u
                            .statuses
                            .iter()
                            .find(|s| s.effect == effect)
                            .map_or(0., |s| s.time);
                        trace.write_f(time).unwrap();
                        counts[5] += usize::from(time > 0.);
                    }
                }
            }
        }
    }
    assert_eq!(counts, [42, 21840, 42, 14432, 233, 156]);
    assert!(
        counts[3] > 11000 && counts[4] > 120 && counts[5] > 40,
        "{counts:?}"
    );
    if let Ok(out) = std::env::var("OXIDE_WEATHER_FIXTURES") {
        eprintln!("weather trace {counts:?}");
        std::fs::write(std::path::Path::new(&out).join("weather.bin"), trace).unwrap();
    }
}

fn checkpoint(w: &DynamicWorld) -> crate::network::world::PersistedWorld {
    let rules = serialize_live_rules_json("{}", &w.wave_rules.read());
    snapshot_persisted_world(
        &w.tiles,
        &w.game_state,
        &w.enemies,
        &w.base_buildings,
        &w.player_profiles,
        &w.building_commands,
        &w.unit_orders,
        &w.team_build_plans.read(),
        w,
        &w.logic_flags,
        &w.puddles,
        rules,
    )
}

#[test]
fn weather_overlaps_survive_rejoin_save_and_old_checkpoints() {
    let w = erekir_test_world();
    let rules = r#"{"weather":[{"always":true,"weather":"rain","intensity":0.5},{"always":true,"weather":"sporestorm"}]}"#;
    *w.wave_rules.write() = parse_wave_rules(rules);
    play(&w);
    for _ in 0..90 {
        assert!(schedule(&w, 1.));
        advance(&w, 1.);
    }
    let original = w.game_state.extras.weather.read().clone();
    assert_eq!(original.entries.len(), 2);
    assert!(original.entries[0].remaining.is_infinite());
    assert!(original.entries[0].opacity > 0. && original.entries[0].opacity < 1.);
    assert!(ambient(&w, 1) > 0. && ambient(&w, 2) > 0. && ambient(&w, 4) < 0.);
    let frames = encode_enemy_entity_snapshots(&w).unwrap();
    assert_eq!(frames.len(), 1);
    let mut body = vec![0, 2, 0, 78];
    for e in &original.entries {
        body.write_i(e.entity_id).unwrap();
        body.write_b(14).unwrap();
        write_sync(&mut body, e).unwrap();
    }
    assert_eq!(frames[0], body);

    let raw = save_msav_world(&w).unwrap();
    let reloaded = erekir_test_world();
    apply_msav_entities(&reloaded, &raw).unwrap();
    assert_eq!(encode_enemy_entity_snapshots(&reloaded).unwrap(), frames);

    let save = checkpoint(&w);
    let path = std::env::temp_dir().join(format!("oxide-weather-{}.json", std::process::id()));
    std::fs::write(&path, serde_json::to_vec(&save).unwrap()).unwrap();
    let loaded = load_tiles(&path, Some((40, 40))).unwrap();
    let other = erekir_test_world();
    apply_loaded_wave_rules(&other, &loaded);
    restore_checkpoint(&other, loaded.weather);
    assert_eq!(*other.game_state.extras.weather.read(), original);
    assert_eq!(other.wave_rules.read().weather, w.wave_rules.read().weather);
    assert!(other.next_enemy_id.load(Ordering::Relaxed) > original.entries[1].entity_id);
    for _ in 0..155 {
        for world in [&w, &other] {
            schedule(world, 1.);
            advance(world, 1.);
        }
        assert_eq!(
            encode_enemy_entity_snapshots(&other).unwrap(),
            encode_enemy_entity_snapshots(&w).unwrap()
        );
    }
    let mut legacy = serde_json::to_value(save).unwrap();
    legacy["weather"]["entries"][0]["opacity"] = serde_json::json!(2);
    std::fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
    assert!(load_tiles(&path, Some((40, 40))).is_err());
    legacy.as_object_mut().unwrap().remove("weather");
    std::fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
    assert!(load_tiles(&path, Some((40, 40))).unwrap().weather.is_none());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn weather_msav_legacy_revisions_reject_bad_or_incomplete_bodies() {
    let w = erekir_test_world();
    for rev in 0..=2 {
        let mut bytes = vec![];
        bytes.write_s(rev).unwrap();
        if rev >= 1 {
            bytes.write_f(-0.25).unwrap();
        }
        for v in [0.5, 180., 0.3] {
            bytes.write_f(v).unwrap();
        }
        bytes.write_s(1).unwrap();
        if rev >= 2 {
            bytes.write_f(0.).unwrap();
            bytes.write_f(-1.).unwrap();
        }
        bytes.write_f(64.).unwrap();
        bytes.write_f(128.).unwrap();
        for len in 0..bytes.len() {
            assert!(restore_entity(&w, 123, &bytes[..len]).is_err())
        }
        let mut extra = bytes.clone();
        extra.push(0);
        assert!(restore_entity(&w, 123, &extra).is_err());
        let mut bad = bytes.clone();
        bad[2..6].copy_from_slice(&f32::NAN.to_be_bytes());
        assert!(restore_entity(&w, 123, &bad).is_err());
        assert!(w.game_state.extras.weather.read().entries.is_empty());
        restore_entity(&w, 123, &bytes).unwrap();
        assert!(restore_entity(&w, 123, &bytes).is_err());
        let event = w.game_state.extras.weather.write().entries.pop().unwrap();
        assert_eq!(event.position, (64., 128.));
        assert_eq!(event.effect_time, if rev == 0 { 0. } else { -0.25 });
        if rev == 2 {
            assert_eq!(event.wind, (0., -1.));
        }
    }
    assert!(restore_entity(&w, 123, &3i16.to_be_bytes()).is_err());
}

#[test]
fn weather_rule_changes_are_atomic_and_staggered_only_at_play() {
    let mut rules = parse_wave_rules(
        r#"{"weather":[{"weather":"unknown"},{},{"weather":"sporestorm","minFrequency":60,"maxFrequency":90}]}"#,
    );
    assert_eq!(rules.weather.len(), 2);
    assert_eq!(rules.weather[0].id, 1);
    let before = rules.clone();
    for invalid in [
        serde_json::json!([{"weather":"rain"},{"weather":"missing"}]),
        serde_json::json!({"always":true}),
        serde_json::json!([{"maxDuration":-1}]),
        serde_json::json!([{"intensity":"strong"}]),
        serde_json::Value::Array(vec![serde_json::json!({}); 257]),
    ] {
        assert!(rules.set_global_rule("weather", &invalid).is_err());
        assert_eq!(rules, before);
    }
    let valid = serde_json::json!([{"maxFrequency":180,"cooldown":4},{"weather":"fog","maxFrequency":120,"cooldown":-1}]);
    rules.set_global_rule("weather", &valid).unwrap();
    let world = erekir_test_world();
    *world.wave_rules.write() = rules;
    play(&world);
    let scheduled = world.wave_rules.read().weather.clone();
    assert_eq!(
        scheduled.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![1, 4]
    );
    assert!(scheduled.iter().all(|r| r.cooldown > 0.));
    world.wave_rules.write().editor = true;
    assert!(!schedule(&world, 15.));
    assert_eq!(world.wave_rules.read().weather, scheduled);
    world.wave_rules.write().editor = false;
    schedule(&world, 0.25);
    assert_eq!(
        world.wave_rules.read().weather[1].cooldown,
        scheduled[1].cooldown - 0.25
    );
}

#[test]
fn null_weather_is_preserved_at_join_then_removed_on_the_first_weather_update() {
    let raw = "{weather:[{weather:null,cooldown:45},{cooldown:351}]}";
    let parsed = parse_wave_rules(raw);
    let json = serialize_live_rules_json(raw, &parsed);
    let world = erekir_test_world();
    *world.wave_rules.write() = parse_wave_rules(&json);
    assert_eq!(world.wave_rules.read().weather, parsed.weather);
    assert_eq!(parsed.weather.len(), 2);
    assert_eq!(parsed.weather[0].id, -1);
    world.wave_rules.write().editor = true;
    assert!(!schedule(&world, 1.));
    assert_eq!(world.wave_rules.read().weather.len(), 2);
    world.wave_rules.write().editor = false;
    schedule(&world, 1.);
    let live = world.wave_rules.read();
    assert_eq!(live.weather.len(), 1);
    assert_eq!(live.weather[0].id, 1);
    assert_eq!(live.weather[0].cooldown, 350.);
    assert!(world.game_state.extras.weather.read().entries.is_empty());
}

/// Legacy JSON kept the weather clock independent of combat. New games
/// share the stream so a subsequent AI scan starts at the native offset.
#[test]
fn weather_and_controller_draws_keep_their_checkpoint_streams() {
    use crate::network::units::controller_intervals;
    for shared in [true, false] {
        let w = erekir_test_world();
        let rules = event(1, 1);
        *w.wave_rules.write() = parse_wave_rules(&rules);
        let mut weather = ArcRand::new(603);
        let mut combat = ArcRand::new(112);
        w.game_state.extras.destruction.lock().rand = combat.clone();
        w.game_state.extras.weather.write().random = weather.state();
        let mut json = serde_json::to_value(checkpoint(&w)).unwrap();
        if !shared {
            json["weather"]
                .as_object_mut()
                .unwrap()
                .remove("shared_random");
        }
        let path = std::env::temp_dir().join(format!(
            "oxide-weather-rand-{}-{shared}.json",
            std::process::id()
        ));
        std::fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
        let saved = load_tiles(&path, Some((40, 40))).unwrap();
        std::fs::remove_file(&path).unwrap();
        let other = erekir_test_world();
        apply_loaded_wave_rules(&other, &saved);
        restore_checkpoint(&other, saved.weather);
        saved
            .combat
            .unwrap()
            .restore_world(&other, saved.driver_bolts);
        assert_eq!(other.game_state.extras.weather.read().shared_random, shared);
        // Simulate earlier work between restore and the first weather event.
        controller_intervals(&other);
        combat.next_float();
        combat.next_float();
        schedule(&other, 1.);
        let stream = if shared { &mut combat } else { &mut weather };
        for _ in 0..3 {
            stream.next_float();
        }
        let events = other.game_state.extras.weather.read();
        assert_eq!(events.entries.len(), 1);
        assert_eq!(events.random, stream.state());
        drop(events);
        assert_eq!(
            controller_intervals(&other),
            (combat.next_float() * 40., combat.next_float() * 60.)
        );
    }
}
