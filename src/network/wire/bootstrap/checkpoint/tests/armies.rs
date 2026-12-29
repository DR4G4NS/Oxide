//! An intact campaign or wave must not become unreadable at unit 4,097.
use super::*;
use crate::network::{
    units::spawn_unit_world,
    wire::persistence::{persist_world_sync, tile_tests::checkpoint},
    world::PersistedWorld,
};

#[test]
fn large_armies_keep_unit_order_across_json_and_native_restart() {
    let save = std::path::PathBuf::from(format!("target/army-{}.json", std::process::id()));
    let raw = source("[]");
    let world = boot(&save, &raw);
    world.wave_rules.write().unit_cap = 10_000;
    let first = spawn_unit_world(&world, 0, 2, 128., 128., 0.).unwrap();
    let mut unit = world.enemies.remove(&first).unwrap().1;
    world.unregister_unit_group(first);
    let ids: Vec<_> = (0..6220).map(|i| 200_000 - 7 * i).collect();
    for &id in &ids {
        unit.id = id;
        world.enemies.insert(id, unit.clone());
        world.register_unit_group(id);
    }
    let file = checkpoint(&world);
    let resumed = boot(&file, &raw);
    fs::remove_file(&file).unwrap();
    assert_eq!(resumed.active_unit_ids(), ids);
    let native = msav_roundtrip::save_msav_world(&resumed).unwrap();
    let restored = boot(&save, &native);
    assert_eq!(restored.active_unit_ids(), ids);
    if let Some(dir) = std::env::var_os("OXIDE_FOG_FIXTURES") {
        fs::write(Path::new(&dir).join("fog-army.msav"), native).unwrap();
    }
}

#[test]
fn an_over_budget_unit_list_cannot_overwrite_the_previous_checkpoint() {
    let file = std::path::PathBuf::from(format!("target/army-limit-{}.json", std::process::id()));
    let previous = br#"{"version":15,"tiles":[],"core_items":[]}"#;
    fs::write(&file, previous).unwrap();
    let mut saved: PersistedWorld = serde_json::from_slice(previous).unwrap();
    let world = boot(&file.with_extension("unused"), &source("[]"));
    let id = spawn_unit_world(&world, 0, 2, 128., 128., 0.).unwrap();
    let unit = world.enemies.remove(&id).unwrap().1;
    saved
        .enemies
        .resize(crate::state::MAX_WORLD_ENTITIES + 1, unit);
    let error = persist_world_sync(&file, &saved).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(fs::read(&file).unwrap(), previous);
    fs::remove_file(&file).unwrap();
}
