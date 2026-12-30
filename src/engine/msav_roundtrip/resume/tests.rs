mod activity;
mod duplicates;
mod movement;
use super::*;
use crate::{
    console::command::ServerCommand,
    engine::{
        msav_roundtrip::{load_msav_world, save_msav_world},
        world_stream::embedded_map_template,
    },
    network::{
        economy::{items_for_team, items_for_team_mut},
        wire::{bootstrap::resume_match, fresh_world_from_template},
        world::WorldStore,
    },
    state::game_state::GameState,
};
use dashmap::DashMap;
use std::{
    io::{Read, Write},
    path::PathBuf,
    sync::Arc,
};

fn path() -> PathBuf {
    std::env::temp_dir().join(format!("oxide-native-load-{}.json", std::process::id()))
}

fn prepared(mode: GameMode) -> DynamicWorld {
    let state = GameState::new();
    state.start_hosting("native-archive".into(), mode);
    fresh_world_from_template(
        &state,
        embedded_map_template().unwrap(),
        "native-archive".into(),
        path(),
    )
    .unwrap()
}

fn archived() -> Vec<u8> {
    let w = prepared(GameMode::Sandbox);
    w.wave_rules.write().infinite_resources = true;
    w.game_state.wave.store(17, Ordering::Relaxed);
    *w.game_state.wave_time.write() = 245.25;
    *w.game_state.simulation_time.write() = 1061.75;
    {
        let mut counts = items_for_team_mut(&w, 1);
        counts.fill(0);
        counts[0] = 437;
        counts[1] = 88;
    }
    *w.game_state.game_stats.write() = GameStats {
        enemy_units_destroyed: 27,
        waves_lasted: 16,
        buildings_built: 7,
        buildings_deconstructed: 3,
        buildings_destroyed: 1,
        units_created: 9,
        placed_block_count: vec![(218, 4), (220, 2)],
        destroyed_block_count: vec![(339, 3)],
        core_item_count: vec![(2, 438), (10, 72)],
    };
    save_msav_world(&w).unwrap()
}

fn check(w: &DynamicWorld, updated: bool) {
    let state = &w.game_state;
    let bump = u32::from(updated);
    assert_eq!(state.wave.load(Ordering::Relaxed), 17 + bump);
    assert_eq!(
        *state.wave_time.read(),
        if updated { 76.125 } else { 245.25 }
    );
    assert_eq!(
        state.simulation_time.tick(),
        if updated { 1257.25 } else { 1061.75 }
    );
    assert_eq!(*state.mode.read(), GameMode::Sandbox);
    assert!(w.wave_rules.read().infinite_resources);
    let counts = items_for_team(w, 1);
    assert_eq!(counts[0], if updated { 299 } else { 437 });
    assert_eq!(counts[1], 88);
    let stats = state.game_stats.read();
    assert_eq!(stats.enemy_units_destroyed, 27);
    assert_eq!(stats.waves_lasted, 16 + bump);
    assert_eq!(stats.buildings_built, 7);
    assert_eq!(stats.buildings_deconstructed, 3);
    assert_eq!(stats.buildings_destroyed, 1);
    assert_eq!(stats.units_created, 9 + bump);
    assert_eq!(stats.placed_block_count, [(218, 4 + bump * 2), (220, 2)]);
    assert_eq!(stats.destroyed_block_count, [(339, 3)]);
    assert_eq!(stats.core_item_count, [(2, 438 + bump * 7), (10, 72)]);
}

#[test]
fn native_msav_keeps_clocks_resources_and_named_statistics_through_official_saves() {
    if let Some(dir) = std::env::var_os("OXIDE_RESUME_READBACK") {
        let bytes = std::fs::read(PathBuf::from(dir).join("resume-official.msav")).unwrap();
        let official = load_msav_world(&bytes, "java-resume").unwrap();
        check(&official, true);
        let roundtrip = save_msav_world(&official).unwrap();
        check(&load_msav_world(&roundtrip, "rust-resume").unwrap(), true);
        return;
    }
    let data = archived();
    check(&load_msav_world(&data, "saved-match").unwrap(), false);
    if let Some(dir) = std::env::var_os("OXIDE_RESUME_FIXTURES") {
        std::fs::write(PathBuf::from(dir).join("resume.msav"), data).unwrap();
    }
}

#[test]
fn native_resume_publishes_a_valid_match_and_leaves_a_live_game_alone_on_invalid_metadata() {
    assert!(
        matches!(ServerCommand::parse("load-msav trial"),Some(ServerCommand::LoadMsav{slot})if slot=="trial")
    );
    assert!(
        matches!(ServerCommand::parse("load-msav"),Some(ServerCommand::LoadMsav{slot})if slot=="1")
    );
    let data = archived();
    let w = prepared(GameMode::Survival);
    let observer = w.game_state.clone();
    observer.wave.store(61, Ordering::Relaxed);
    observer.game_stats.write().units_created = 64;
    let items = items_for_team(&w, 1);
    let store = WorldStore::new(w);
    let original = store.load();
    let peers = DashMap::new();
    let mut plain = Vec::new();
    flate2::read::ZlibDecoder::new(&data[..])
        .read_to_end(&mut plain)
        .unwrap();
    let offset = plain.windows(7).position(|v| v == b"1061.75").unwrap();
    plain[offset..offset + 7].copy_from_slice(b"invalid");
    let mut deflater = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    deflater.write_all(&plain).unwrap();
    let invalid = deflater.finish().unwrap();
    let error = resume_match(&store, &peers, invalid, "backup", None).unwrap_err();
    assert!(error.to_string().contains("tick"), "{error}");
    assert!(Arc::ptr_eq(&original, &store.load()));
    assert_eq!(observer.wave.load(Ordering::Relaxed), 61);
    assert_eq!(observer.game_stats.read().units_created, 64);
    assert_eq!(items_for_team(&store.load(), 1), items);
    let update = resume_match(&store, &peers, data, "backup", None).unwrap();
    assert_eq!(update.map_name, "native-archive");
    let current = store.load();
    assert!(!Arc::ptr_eq(&original, &current));
    assert_eq!(observer.wave.load(Ordering::Relaxed), 17);
    assert_eq!(observer.game_stats.read().units_created, 9);
    assert_eq!(*observer.mode.read(), GameMode::Sandbox);
    assert!(!Arc::ptr_eq(&observer.extras, &current.game_state.extras));
    check(&current, false);
    std::fs::remove_file(path()).unwrap();
}

#[test]
fn native_load_and_rotation_keep_process_time_separate_from_the_round_tick() {
    use crate::network::wire::{bootstrap::host_map, persistence::tile_tests::restarted};

    let data = archived();
    let w = load_msav_world(&data, &format!("oxide-clock-test-{}", std::process::id())).unwrap();
    let time = w.game_state.simulation_time.clone();
    let store = WorldStore::new(Arc::into_inner(w).unwrap());
    let peers = DashMap::new();
    assert_eq!(time.tick(), 1061.75);
    assert_eq!(time.snapshot().timers, 0.);
    for _ in 0..375 {
        assert_eq!(time.advance(7.), 4.);
    }
    time.advance(0.125);
    let before = time.snapshot();
    assert_eq!(before.timers, 1500.125);
    assert_eq!(before.tick, 3686.875);

    // A rejected native save must leave both clocks untouched.
    assert!(resume_match(&store, &peers, vec![0], "invalid", None).is_err());
    assert_eq!(time.snapshot(), before);
    resume_match(&store, &peers, data.clone(), "valid", None).unwrap();
    assert_eq!(time.tick(), 1061.75);
    assert_eq!(time.snapshot().timers, before.timers);
    let current = store.load();
    let clock = current.game_state.simulation_time.snapshot();
    assert_eq!(clock, time.snapshot());
    let boot = restarted(&current, "timer-checkpoint", &data);
    assert_eq!(boot.game_state.simulation_time.snapshot(), clock);
    host_map(&store, &peers, "maze", "survival", None).unwrap();
    assert_eq!(time.tick(), 0.);
    assert_eq!(time.snapshot().timers, before.timers);
    assert_eq!(
        store.load().game_state.simulation_time.snapshot(),
        time.snapshot()
    );
    std::fs::remove_file(&store.load().save_path).unwrap();
}

#[test]
fn native_stock_above_capacity_survives_a_deposit_and_a_complete_checkpoint() {
    use crate::network::core_inventory::{
        core_item_capacity, deposit_core_items, normalize_loaded_inventories,
    };
    let original = prepared(GameMode::Survival);
    let excess = i32::MAX / 2;
    items_for_team_mut(&original, 1)[0] = excess;
    let raw = save_msav_world(&original).unwrap();
    let loaded = load_msav_world(&raw, "oversupply").unwrap();
    let capacity = core_item_capacity(&loaded, 1);
    assert!((1..excess).contains(&capacity));
    for incinerate in [false, true] {
        loaded.wave_rules.write().core_incinerates = incinerate;
        // Even with incineration, CoreBuild caps a stack offer at
        // i32::MAX / 2. No call to handleStack may trim the imported stock.
        assert_eq!(deposit_core_items(&loaded, 1, 0, 50), 0);
        assert_eq!(items_for_team(&loaded, 1)[0], excess);
    }
    normalize_loaded_inventories(&loaded, true);
    assert_eq!(items_for_team(&loaded, 1)[0], excess);
    let saved = save_msav_world(&loaded).unwrap();
    let resumed = load_msav_world(&saved, "oversupply").unwrap();
    assert_eq!(items_for_team(&resumed, 1)[0], excess);
    normalize_loaded_inventories(&resumed, false);
    assert_eq!(items_for_team(&resumed, 1)[0], capacity);
}

#[test]
fn tick_tags_round_via_the_same_decimal_reader_as_logic_constants() {
    // Accumulating two frames often puts the double clock exactly halfway
    // between consecutive floats. The textual tag is not itself that tie.
    let mut meta = NetworkMetadata {
        rules: "{}".into(),
        locales: "{}".into(),
        tags: vec![
            ("tick".into(), String::new()),
            ("wavetime".into(), String::new()),
        ],
    };
    let rules = WaveRules::default();
    let mut out = Vec::new();
    let mut sample = |tag: &str| {
        meta.tags[0].1 = tag.into();
        meta.tags[1].1 = tag.into();
        let from_map = Round::read(&meta, &rules).map_or(f32::NAN, |v| {
            assert_eq!(v.tick.to_bits(), v.countdown.to_bits());
            v.tick
        });
        let decimal = crate::engine::arc_number::parse(tag).unwrap_or(f64::NAN);
        crate::network::codec::Writes::write_utf(&mut out, tag).unwrap();
        out.extend_from_slice(&from_map.to_be_bytes());
        out.extend_from_slice(&decimal.to_be_bytes());
        from_map
    };
    let original = sample("1.0899813771247864");
    for i in 0..4096 {
        let bits = 0x3f80_0000 + i * 50_003;
        let a = f64::from(f32::from_bits(bits));
        let b = f64::from(f32::from_bits(bits + 1));
        sample(&((a + b) * 0.5).to_string());
        sample(&(a * 0.123456789).to_string());
    }
    for s in [
        "0",
        "-0",
        "0.0",
        "-0.0",
        ".1",
        "1.",
        "+3.75",
        "2F",
        "17.625f",
        ".25e+3",
        "3E-3",
        "-.500",
        "1.001e9",
        "0.0000000000000000005",
        "0.99999999999999999999",
        "12.345678901234567890987654321",
        "9007199254740993",
        "9223372036854775807",
        "9223372036854775808",
        "1..5",
        "1e",
        "1e999",
        "1e-400",
        "1.2e3.4",
        "n/a",
        ".",
        "0.12345678901234567890x",
        " 12",
        "23 ",
        "",
        "5.2e20",
        "3.2e-40",
        "４０１",
        "+١.２٥e+２",
        "𝟙",
        "४२.৫৬f",
        "0.12345678901234567٩0",
        "0.123456789012345678٩",
        "999999999999999999.０１２３４５６７８９",
        "1e-२",
        "-۰.۰",
        "۰xFF",
        "９223372036854775808",
        "++.２",
    ] {
        sample(s);
    }
    if let Some(dir) = std::env::var_os("OXIDE_TIME_FIXTURES") {
        std::fs::write(PathBuf::from(dir).join("decimal.bin"), out).unwrap();
    }
    assert_eq!(
        original.to_bits(),
        (1.0899813771247864_f64 as f32).to_bits()
    );
}

#[test]
fn checkpoint_keeps_subtick_values_without_decimal_drift() {
    let times: Vec<_> = (0..4096)
        .map(|tick| tick as f64 + 1.0899813771247864)
        .collect();
    let encoded = serde_json::to_vec(&times).unwrap();
    let decoded: Vec<f64> = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(times.len(), decoded.len());
    for (a, b) in times.into_iter().zip(decoded) {
        assert_eq!(a.to_bits(), b.to_bits(), "tick={a} resumed={b}");
    }
}
