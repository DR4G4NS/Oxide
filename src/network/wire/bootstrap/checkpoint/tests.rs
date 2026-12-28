use super::*;
use crate::{
    engine::{
        msav_roundtrip,
        save_io::{write_msav_complete, MsavWorld},
        world_stream,
    },
    network::{
        buildings::construction::project_world,
        wire::bootstrap::{switch_match, HostMapSource},
    },
    state::game_state::GameMode,
};
use dashmap::DashMap;
use std::{fs, sync::Arc};

fn source(filters: &str) -> Vec<u8> {
    let tags = [
        ("name", "springs"),
        ("mapname", "springs"),
        ("rules", "{}"),
        ("width", "32"),
        ("height", "32"),
        ("build", "160"),
        ("genfilters", filters),
    ]
    .into_iter()
    .map(|(k, v)| (k.into(), v.into()))
    .collect();
    write_msav_complete(
        &tags,
        13,
        &MsavWorld {
            width: 32,
            height: 32,
            floors: &[33; 1024],
            overlays: &[0; 1024],
            blocks: &[0; 1024],
            team_blocks: None,
            dynamic_tiles: &DashMap::new(),
            enemy_units: &[],
            puddles: &[],
            runtime: None,
        },
    )
    .unwrap()
}

fn layers(world: &DynamicWorld) -> (Vec<i16>, Vec<i16>, Vec<i16>) {
    let map = world_stream::inspect_map(&project_world(world).unwrap().template).unwrap();
    (map.floors, map.overlays, map.blocks)
}

fn boot(save: &Path, source: &[u8]) -> DynamicWorld {
    let state = GameState::new();
    state.start_hosting("springs".into(), GameMode::Survival);
    let template =
        world_stream::replace_map_from_msav(world_stream::embedded_template(), source).unwrap();
    startup(
        &state,
        template,
        "springs".into(),
        save,
        Some(source),
        &Administration::with_file(save.with_extension("admin")),
    )
    .unwrap()
}

#[test]
fn generated_terrain_rejoins_restarts_and_restores_slots_without_rerolling() {
    let dir = std::path::PathBuf::from(format!(
        "target/filter-checkpoint-{}-{}",
        std::process::id(),
        rand::random::<u32>()
    ));
    fs::create_dir_all(&dir).unwrap();
    let save = dir.join("main.json");
    let saved_slot = dir.join("main-other.json");
    let raw = source(
        r#"[{class:scatter,block:boulder,chance:0.4},{class:ore,threshold:0.54},{class:logic,code:"setblock floor @ice 4 27 0 0\nsetblock ore @ore-lead 4 26 0 0"}]"#,
    );
    let store = WorldStore::new(boot(&save, &raw));
    let fresh = store.load();
    let first = layers(&fresh);
    assert_eq!(first.0[27 * 32 + 4], 74);
    assert_eq!(first.1[26 * 32 + 4], 168);
    assert!((280..540).contains(&first.2.iter().filter(|&&id| id == 111).count()));
    assert_eq!(layers(&fresh), first);
    let native = msav_roundtrip::save_msav_world(&fresh).unwrap();
    let resumed = msav_roundtrip::load_msav_world(&native, "springs").unwrap();
    assert_eq!(layers(&resumed), first);
    assert_eq!(*resumed.game_state.extras.terrain_seed.lock(), None);

    let peers = DashMap::new();
    let admin = Administration::with_file(save.with_extension("admin"));
    let roll = || {
        switch_match(
            &store,
            &peers,
            HostMapSource::Msav(raw.clone()),
            "springs".into(),
            Some(GameMode::Survival),
            Some(&admin),
            None,
        )
        .unwrap()
    };
    roll();
    let checkpoint = layers(&store.load());
    assert_ne!(first.2, checkpoint.2);
    assert_eq!(layers(&boot(&save, &raw)), checkpoint);
    fs::copy(&save, &saved_slot).unwrap();
    roll();
    let replacement = store.load();
    assert_ne!(layers(&replacement).2, checkpoint.2);
    assert!(slot(&store, &dir.join("missing.json"), &admin).is_err());
    assert!(Arc::ptr_eq(&replacement, &store.load()));
    slot(&store, &saved_slot, &admin).unwrap();
    assert!(!Arc::ptr_eq(&replacement, &store.load()));
    assert!(replacement.game_state.extras.save_epoch.lock().is_none());
    assert_eq!(layers(&store.load()), checkpoint);
    assert_eq!(layers(&boot(&save, &raw)), checkpoint);

    let mut legacy: serde_json::Value = serde_json::from_slice(&fs::read(&save).unwrap()).unwrap();
    legacy
        .as_object_mut()
        .unwrap()
        .remove("terrain_seed")
        .unwrap();
    fs::write(&save, serde_json::to_vec(&legacy).unwrap()).unwrap();
    let legacy = layers(&boot(&save, &raw));
    assert!(legacy.2.iter().all(|&b| b == 0));
    assert_eq!(legacy.0[27 * 32 + 4], 74);
    fs::remove_dir_all(dir).unwrap();
}
