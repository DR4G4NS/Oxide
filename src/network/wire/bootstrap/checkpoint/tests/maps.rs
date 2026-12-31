use super::*;
use crate::network::wire::persistence::load_tiles;
use crate::state::game_state::MapBase;
use std::path::PathBuf;

fn directory() -> PathBuf {
    let dir = PathBuf::from(format!("target/map-basis-{:016x}", rand::random::<u64>()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn same_name_and_dimensions_do_not_make_two_map_bases_interchangeable() {
    let dir = directory();
    let save = dir.join("world.json");
    let original = source("[]");
    let changed = source("[{class:scatter,block:boulder,chance:1}]");
    let store = WorldStore::new(boot(&save, &original));
    let admin = Administration::with_file(dir.join("admin.json"));
    let play = |bytes: &[u8], mode| {
        switch_match(
            &store,
            &DashMap::new(),
            HostMapSource::Msav(bytes.to_owned()),
            "springs".into(),
            Some(mode),
            Some(&admin),
            None,
        )
        .unwrap()
    };
    play(&original, GameMode::Sandbox);
    let slot_file = dir.join("world-first.json");
    fs::copy(&save, &slot_file).unwrap();
    let base = fs::read_dir(dir.join("match-bases"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let first = layers(&store.load());
    play(&changed, GameMode::Survival);
    let active = store.load();
    assert_ne!(first, layers(&active));
    fs::write(&base, &changed).unwrap();
    assert!(initial_map(&GameState::new(), &slot_file, None).is_err());
    assert!(slot(&store, &slot_file, &admin).is_err());
    assert!(Arc::ptr_eq(&active, &store.load()));
    fs::write(&base, &original).unwrap();
    slot(&store, &slot_file, &admin).unwrap();
    assert_eq!(layers(&store.load()), first);
    let (key, bytes) = initial_map(&GameState::new(), &save, None)
        .unwrap()
        .unwrap();
    assert_eq!(key, "springs");
    assert_eq!(bytes, original);
    let resumed = boot(&save, &bytes);
    assert_eq!(*resumed.game_state.mode.read(), GameMode::Sandbox);
    assert_eq!(layers(&resumed), first);
    let mut tampered = original.clone();
    let index = tampered.len() / 2;
    tampered[index] ^= 1;
    fs::write(&base, tampered).unwrap();
    assert!(initial_map(&GameState::new(), &save, None).is_err());
    assert!(initial_map(&GameState::new(), &save, Some(&base)).is_ok());
    let loaded = load_tiles(&save, Some((32, 32))).unwrap();
    assert!(super::super::maps::on_startup(&GameState::new(), &loaded, Some(&changed)).is_err());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_checkpoint_cannot_supply_a_map_path_and_unpublished_bases_are_removed() {
    use crate::network::wire::bootstrap::campaign::PendingArchives;
    let dir = directory();
    let save = dir.join("world.json");
    let raw = source("[]");
    let external = dir.join("elsewhere.msav");
    fs::write(&external, &raw).unwrap();
    let value = serde_json::json!({
        "map_name":external,
        "map_start":{"base":MapBase::of(Some(&raw),None),"mode":"survival"}
    });
    fs::write(&save, value.to_string()).unwrap();
    assert!(initial_map(&GameState::new(), &save, None).is_err());
    assert_eq!(
        initial_map(&GameState::new(), &save, Some(&external))
            .unwrap()
            .unwrap()
            .1,
        raw
    );
    let first = dir.join("match-bases/test.msav");
    let mut pending = PendingArchives::default();
    pending.write_new(first.clone(), &raw).unwrap();
    assert!(pending.write_new(first.clone(), &[0]).is_err());
    assert_eq!(fs::read(&first).unwrap(), raw);
    drop(pending);
    assert!(!first.exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_explicit_map_pins_one_base_and_can_recover_without_overwriting_older_slots() {
    let dir = directory();
    let save = dir.join("world.json");
    let source = source("[]");
    let world = boot(&save, &source);
    let base = || world.game_state.extras.map_base.lock().unwrap();
    assert_eq!(base(), MapBase::of(Some(&source), None));
    retain_explicit_file(&world, &source).unwrap();
    let original = base();
    let MapBase::Msav {
        archive: Some(id), ..
    } = original
    else {
        panic!("no archive for startup file");
    };
    retain_explicit_file(&world, &source).unwrap();
    assert_eq!(base(), original);
    let archives = dir.join("match-bases");
    assert_eq!(fs::read_dir(&archives).unwrap().count(), 1);
    let damaged = archives.join(format!("{id:016x}.msav"));
    fs::write(&damaged, b"incomplete").unwrap();
    retain_explicit_file(&world, &source).unwrap();
    assert_ne!(base(), original);
    assert_eq!(fs::read(&damaged).unwrap(), b"incomplete");
    fs::write(
        &save,
        serde_json::json!({
            "map_name":"springs",
            "map_start":{"base":base(),"mode":"survival"}
        })
        .to_string(),
    )
    .unwrap();
    assert_eq!(
        initial_map(&GameState::new(), &save, None)
            .unwrap()
            .unwrap()
            .1,
        source
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn multiplayer_titles_survive_native_saves_and_the_next_network_world() {
    use crate::{
        compat_target::SimulationVersion,
        engine::{campaign_maps::CampaignArchive, map_catalog::MapCatalog},
    };
    let output = std::env::var_os("OXIDE_ROTATION").map(PathBuf::from);
    let (version, jar) = output
        .as_ref()
        .map_or((SimulationVersion::Current, None), |_| {
            let path = PathBuf::from(std::env::var_os("OXIDE_CAMPAIGN_JAR").unwrap());
            [SimulationVersion::Current, SimulationVersion::Previous]
                .into_iter()
                .find_map(|v| {
                    CampaignArchive::open(&path, v)
                        .ok()
                        .map(|archive| (v, Some(archive)))
                })
                .unwrap()
        });
    let dir = directory();
    let catalog = MapCatalog::installed(jar.as_ref());
    let cases: &[(&str, &str)] = if jar.is_some() {
        &[("maze", "Maze"), ("mudFlats", "Mud Flats")]
    } else {
        &[("groundZero", "Ground Zero")]
    };
    for &(key, title) in cases {
        let raw = catalog.load(key).unwrap().unwrap();
        let mut state = GameState::new();
        state.campaign_archive = jar.clone();
        state.simulation_version = version;
        state.start_hosting(key.into(), GameMode::Survival);
        let save = dir.join(format!("{key}.json"));
        let world = startup(
            &state,
            world_stream::replace_map_from_msav(world_stream::embedded_template(), &raw).unwrap(),
            key.into(),
            &save,
            Some(&raw),
            &Administration::with_file(dir.join("admin.json")),
        )
        .unwrap();
        let bytes = msav_roundtrip::export_msav_world(&world).unwrap();
        assert_eq!(
            crate::engine::SaveIO::read_meta(bytes.as_slice())
                .unwrap()
                .map_name,
            title
        );
        let store = WorldStore::new(world);
        let loaded = crate::network::wire::bootstrap::resume_match(
            &store,
            &DashMap::new(),
            bytes.clone(),
            "slot",
            None,
        )
        .unwrap();
        let view = store.load();
        assert_eq!(loaded.map_name, key);
        assert_eq!(view.game_state.map_title.read().as_deref(), Some(title));
        let projection = project_world(&view).unwrap();
        let join = world_stream::personalize_current_with_state_mode(
            &projection.template,
            1_000_001,
            "Explorer",
            -1,
            (80., 80.),
            11,
            77.,
            913.,
        )
        .unwrap();
        assert!(world_stream::inspect_metadata(&join)
            .unwrap()
            .tags
            .contains(&("name".to_owned(), title.to_owned())));
        if let Some(root) = output.as_ref() {
            fs::write(root.join(format!("rotation-{key}.msav")), bytes).unwrap();
            fs::write(root.join(format!("rotation-{key}.net")), join).unwrap();
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn named_slots_use_their_own_dimensions_and_require_an_identified_base_to_switch() {
    let dir = directory();
    let save = dir.join("world.json");
    let admin = Administration::with_file(dir.join("admin.json"));
    let raw = source("[{class:scatter,block:boulder,chance:0.25}]");
    let store = WorldStore::new(boot(&save, &raw));
    let switch = |source, name: &str| {
        switch_match(
            &store,
            &DashMap::new(),
            source,
            name.into(),
            Some(GameMode::Survival),
            Some(&admin),
            None,
        )
        .unwrap()
    };
    switch(HostMapSource::Msav(raw.clone()), "springs");
    let small = dir.join("small.json");
    fs::copy(&save, &small).unwrap();
    let first = layers(&store.load());
    switch(HostMapSource::EmbeddedTemplate, "maze");
    let large = dir.join("large.json");
    fs::copy(&save, &large).unwrap();
    let active = store.load();
    let second = layers(&active);
    assert_ne!(active.width, 32);
    let old_slot = dir.join("old.json");
    let mut old: serde_json::Value = serde_json::from_slice(&fs::read(&small).unwrap()).unwrap();
    old.as_object_mut().unwrap().remove("map_start");
    fs::write(&old_slot, serde_json::to_vec(&old).unwrap()).unwrap();
    let before = fs::read(&save).unwrap();
    assert!(slot(&store, &old_slot, &admin).is_err());
    assert!(Arc::ptr_eq(&active, &store.load()));
    assert_eq!(fs::read(&save).unwrap(), before);

    slot(&store, &small, &admin).unwrap();
    assert_eq!(*active.game_state.map_name.read(), "springs");
    assert_eq!(store.load().width, 32);
    assert_eq!(layers(&store.load()), first);
    slot(&store, &old_slot, &admin).unwrap();
    assert_eq!(layers(&store.load()), first);
    slot(&store, &large, &admin).unwrap();
    assert_eq!(*active.game_state.map_name.read(), "maze");
    assert_eq!(store.load().width, active.width);
    assert_eq!(layers(&store.load()), second);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn only_operator_pauses_survive_a_new_world_and_failed_hosts_do_not_resume_play() {
    use crate::network::{session, simulation::update_pvp_auto_pause};
    let dir = directory();
    let save = dir.join("world.json");
    let admin = Administration::with_file(dir.join("admin.json"));
    let raw = source("[]");
    let peers = DashMap::new();
    let store = WorldStore::new(boot(&save, &raw));
    let install = |bytes: &[u8], mode| {
        switch_match(
            &store,
            &peers,
            HostMapSource::Msav(bytes.to_vec()),
            "springs".into(),
            Some(mode),
            Some(&admin),
            None,
        )
    };
    let state = store.load().game_state.clone();
    for stop in [false, true] {
        for pause in ["waiting", "empty", "manual"] {
            install(&raw, GameMode::Pvp).unwrap();
            let world = store.load();
            match pause {
                "waiting" => {
                    update_pvp_auto_pause(&world);
                    assert!(state.pvp_auto_paused.load(Ordering::Relaxed));
                }
                "empty" => {
                    world.strategy.activity.lock().empty_pause = true;
                    state.is_paused.store(true, Ordering::Relaxed);
                }
                _ => state.is_paused.store(true, Ordering::Relaxed),
            }
            assert!(install(&[0], GameMode::Survival).is_err());
            assert!(state.is_paused.load(Ordering::Relaxed));
            if stop {
                session::stop_hosting(&world, &peers, &admin);
                update_pvp_auto_pause(&world);
                assert!(!state.is_hosting.load(Ordering::Relaxed));
                assert_eq!(state.is_paused.load(Ordering::Relaxed), pause == "manual");
            }
            install(&raw, GameMode::Survival).unwrap();
            assert!(!state.pvp_auto_paused.load(Ordering::Relaxed));
            assert_eq!(
                state.is_active(),
                pause != "manual",
                "stop={stop} pause={pause}"
            );
            state.is_paused.store(false, Ordering::Relaxed);
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn spatial_targets_keep_swapped_sites_in_json_and_rescan_native_tiles() {
    use crate::network::{
        buildings::construction::replacement::set_network_block,
        wire::persistence::tile_tests::checkpoint,
    };
    let dir = directory();
    let raw = source("[]");
    let save = dir.join("world.json");
    let store = WorldStore::new(boot(&save, &raw));
    let w = store.load();
    let order = |w: &DynamicWorld| {
        let mut ids = Vec::new();
        w.strategy.target_sites.read().as_ref().unwrap().visit_rect(
            [80., 80., 96., 96.],
            |team| team == 2,
            |p| ids.push(p),
        );
        ids
    };
    let [a, b, c, d] = [(21, 16), (12, 19), (13, 12), (16, 21)].map(|(x, y)| (x << 16) | y);
    for p in [a, b, c, d] {
        set_network_block(&w, p, 216, 2);
    }
    assert_eq!(order(&w), [a, b, c, d]);
    set_network_block(&w, a, 0, 0);
    assert_eq!(order(&w), [d, b, c]);
    let file = checkpoint(&w);
    let restarted = boot(&file, &raw);
    assert_eq!(order(&restarted), [d, b, c]);
    set_network_block(&w, d, 0, 0);
    let admin = Administration::with_file(dir.join("admin.json"));
    slot(&store, &file, &admin).unwrap();
    assert_eq!(order(&store.load()), [d, b, c]);

    let native = msav_roundtrip::save_msav_world(&restarted).unwrap();
    let restored = msav_roundtrip::load_msav_world(&native, "springs").unwrap();
    assert_eq!(order(&restored), [c, b, d]);
    if let Some(folder) = std::env::var_os("OXIDE_SQUAD_FIXTURES") {
        fs::write(PathBuf::from(folder).join("site-order.msav"), native).unwrap();
    }
}

#[test]
fn paused_legacy_avatar_reopens_before_first_turn_with_its_original_map() {
    use crate::{
        compat_target::SimulationVersion,
        network::{
            outbound::NOOP,
            simulation::simulate_all_unit_statuses,
            wire::persistence::{
                decode_checkpoint, materialize_checkpoint, tile_tests::checkpoint,
            },
            world::PersistedWorldCompat,
        },
    };
    let raw = fs::read("tests/fixtures/msav-world-entities/v5-archipelago-poly.msav").unwrap();
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let dir = directory();
        let save = dir.join("world.json");
        let named = dir.join("world-paused.json");
        let admin = Administration::with_file(dir.join("admin.json"));
        let start = || {
            let state = GameState {
                simulation_version: version,
                ..GameState::new()
            };
            state.start_hosting("cropped".into(), GameMode::Survival);
            state.is_paused.store(true, Ordering::Relaxed);
            let template =
                world_stream::replace_map_from_msav(world_stream::embedded_template(), &raw)
                    .unwrap();
            startup(
                &state,
                template,
                "cropped".into(),
                &save,
                Some(&raw),
                &admin,
            )
            .unwrap()
        };
        let original = start();
        assert_eq!((original.width, original.height), (4, 4));
        retain_explicit_file(&original, &raw).unwrap();
        let id = original.active_unit_ids()[0];
        let first = original.enemies.get(&id).unwrap().clone();
        let verify = |w: &DynamicWorld| {
            assert_eq!(w.active_unit_ids(), [id]);
            let u = w.enemies.get(&id).unwrap();
            assert_eq!(
                (u.unit_type, u.entity_class, u.spawned_by_core),
                (37, 18, true)
            );
            assert_eq!((u.x, u.y, u.health), (first.x, first.y, first.health));
        };
        verify(&original);
        fs::rename(checkpoint(&original), &save).unwrap();
        let boot = start();
        verify(&boot);
        fs::rename(checkpoint(&boot), &named).unwrap();
        let store = WorldStore::new(boot);
        slot(&store, &named, &admin).unwrap();
        let resumed = store.load();
        verify(&resumed);
        if let Some(root) = std::env::var_os("OXIDE_ORIGIN_FIXTURES") {
            let out = Path::new(&root);
            fs::write(out.join("cropped.msav"), &raw).unwrap();
            fs::write(
                out.join(format!("cropped-{}.msav", version.name())),
                msav_roundtrip::save_msav_world(&resumed).unwrap(),
            )
            .unwrap();
        }
        assert!(simulate_all_unit_statuses(&resumed, &NOOP, 1.));
        assert!(resumed.active_unit_ids().is_empty());

        // Exercise the body validator without combat/group references
        // that would independently reject a missing ID.
        for edit in 0..7 {
            let bytes = fs::read(&named).unwrap();
            let mut data = decode_checkpoint(&bytes).unwrap();
            let PersistedWorldCompat::Current(ref mut saved) = data else {
                panic!()
            };
            saved.combat = None;
            saved.entity_groups = None;
            let body = &mut saved.enemies[0];
            match edit {
                0 => body.x += 1.,
                1 => body.y += 1.,
                2 => body.spawned_by_core = false,
                3 => body.entity_class = 31,
                4 => body.team = 2,
                5 => {
                    let mut copy = body.clone();
                    copy.id += 1;
                    saved.enemies.push(copy);
                }
                _ => {}
            }
            let basis = (edit != 6).then_some((raw.as_slice(), version));
            let loaded = materialize_checkpoint(data, &bytes, (4, 4), basis).unwrap();
            assert_eq!(loaded.enemies.len(), usize::from(edit == 5), "edit {edit}");
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
