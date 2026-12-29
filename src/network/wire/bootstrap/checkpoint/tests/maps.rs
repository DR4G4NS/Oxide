use super::*;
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
