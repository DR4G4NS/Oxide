//! Profile counts track distinct visitors, independently of live sockets.
use super::*;
use crate::network::{units::respawn::fresh_profile, wire::persistence::tile_tests::checkpoint};

#[test]
fn disconnected_visitors_survive_cold_and_hot_restarts_without_spawning() {
    let raw = source("[]");
    let path = std::path::PathBuf::from(format!("target/profiles-{}.json", std::process::id()));
    let world = boot(&path, &raw);
    // Reuse the same connection and unit IDs across consecutive visits.
    for n in 0..1025 {
        let uuid = format!("visitor-{n:05}");
        let mut guest = fresh_profile(&world, 1, 1_000_001, 2_000_001, uuid.clone());
        guest.flag = n as f64;
        world.player_profiles.insert(uuid, guest);
    }
    let save = checkpoint(&world);
    let old = boot(&save, &raw);
    for n in 0..1025 {
        let uuid = format!("visitor-{n:05}");
        assert_eq!(old.player_profiles.get(&uuid).unwrap().flag, n as f64);
    }
    let store = WorldStore::new(old);
    switch_match(
        &store,
        &DashMap::new(),
        HostMapSource::Msav(raw.clone()),
        "springs".into(),
        Some(GameMode::Survival),
        Some(&Administration::with_file(save.with_extension("admin"))),
        None,
    )
    .unwrap();
    for after in [store.load(), Arc::new(boot(&save, &raw))] {
        assert_eq!(after.player_profiles.len(), 1025);
        assert_eq!(after.player_profiles.get("visitor-01024").unwrap().flag, 0.);
        assert!(after.players.is_empty());
        assert!(after.active_unit_ids().is_empty());
    }
    fs::remove_file(save).unwrap();
}

#[test]
fn oversized_sections_leave_the_previous_checkpoint_intact() {
    use crate::network::{
        wire::persistence::{load_tiles, persist_world_sync},
        world::{PersistedPuddle, PersistedWorld},
    };
    let raw = source("[]");
    let temp = std::path::PathBuf::from(format!("target/sizes-{}.json", std::process::id()));
    let world = boot(&temp, &raw);
    let file = checkpoint(&world);
    let bytes = fs::read(&file).unwrap();
    let mut saved: PersistedWorld = serde_json::from_slice(&bytes).unwrap();
    let check = |state: &PersistedWorld, section: &str| {
        let error = persist_world_sync(&file, state).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert!(error.to_string().contains(section), "{error}");
        assert_eq!(fs::read(&file).unwrap(), bytes);
        load_tiles(&file, Some((32, 32))).unwrap();
    };
    saved.players.resize(
        crate::state::MAX_WORLD_ENTITIES + 1,
        fresh_profile(&world, 1, 1, 2, "returning".into()),
    );
    check(&saved, "player profiles");
    saved.players.clear();
    saved.puddles.resize(
        65_537,
        PersistedPuddle {
            position: 0,
            center: None,
            liquid: 0,
            amount: 1.,
            entity_id: 4,
        },
    );
    check(&saved, "puddles");
    saved.puddles.clear();
    saved.fires.resize(
        65_537,
        (
            0,
            crate::network::buildings::puddles::FireState {
                center: (0., 0.),
                time: 1.,
                lifetime: 60.,
                damage_timer: 0.,
                puddle_flammability: 0.,
                spread_timer: 0.,
                fireball_timer: 0.,
                entity_id: 5,
            },
        ),
    );
    check(&saved, "fires");
    saved.fires.clear();
    saved.launches.resize(
        crate::state::MAX_WORLD_ENTITIES + 1,
        crate::state::launch::Flight {
            id: 6,
            team: 1,
            at: (0., 0.),
            elapsed: 1.,
            lifetime: 60.,
            cargo: Vec::new(),
            smoke_at: 0.,
        },
    );
    check(&saved, "launches");
    saved.launches.clear();
    saved.logic_flags.resize(4097, ("ready".into(), 1.));
    check(&saved, "logic flags");
    saved.logic_flags.clear();
    saved.rules_json = " ".repeat(1_048_577);
    check(&saved, "rule bytes");
    fs::remove_file(file).unwrap();
}

#[test]
fn compact_and_indented_world_files_restore_the_same_disconnected_profile() {
    let raw = source("[]");
    let path = std::path::PathBuf::from(format!("target/compact-{}.json", std::process::id()));
    let world = boot(&path, &raw);
    let id = "visitor-α".to_owned();
    let mut guest = fresh_profile(&world, 9, 1_000_009, 2_000_009, id.clone());
    guest.flag = 19.25;
    world.player_profiles.insert(id.clone(), guest);
    let save = checkpoint(&world);
    let compact = fs::read(&save).unwrap();
    let saved: crate::network::world::PersistedWorld = serde_json::from_slice(&compact).unwrap();
    let indented = serde_json::to_vec_pretty(&saved).unwrap();
    assert!(compact.len() < indented.len());
    let parsed = |bytes: &[u8]| serde_json::from_slice::<serde_json::Value>(bytes).unwrap();
    assert_eq!(parsed(&compact), parsed(&indented));
    for bytes in [&compact, &indented] {
        fs::write(&save, bytes).unwrap();
        let restored = boot(&save, &raw);
        assert_eq!(restored.player_profiles.get(&id).unwrap().flag, 19.25);
        assert!(restored.players.is_empty());
        assert!(restored.active_unit_ids().is_empty());
    }
    fs::remove_file(save).unwrap();
}
