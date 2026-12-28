use super::{load_tiles, persist_tiles};
use crate::{
    engine::msav_roundtrip::{rules_json_from_world, save_msav_world},
    network::world::{DynamicTile, DynamicWorld},
};
use std::{fs, path::PathBuf};

pub(crate) fn checkpoint(w: &DynamicWorld) -> PathBuf {
    let path = PathBuf::from(format!("target/tile-save-{}.json", std::process::id()));
    persist_tiles(
        &path,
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
        rules_json_from_world(w),
    )
    .unwrap();
    path
}

/// Reopen the same native source and the JSON checkpoint through the
/// server startup path. CheckCatalog reads the resulting Save13 file.
pub(crate) fn reboot(w: &DynamicWorld, name: &str, source: &[u8]) -> Vec<u8> {
    save_msav_world(&restarted(w, name, source)).unwrap()
}

pub(crate) fn restarted(w: &DynamicWorld, name: &str, source: &[u8]) -> DynamicWorld {
    use crate::{
        network::wire::bootstrap::checkpoint::startup,
        state::{administration::Administration, game_state::GameState},
    };
    let path = checkpoint(w);
    let state = GameState::new();
    let map = w.game_state.map_name.read().clone();
    state.start_hosting(map.clone(), *w.game_state.mode.read());
    let boot = startup(
        &state,
        w.network_template.as_ref().clone(),
        map,
        &path,
        Some(source),
        &Administration::with_file(path.with_extension("admin")),
    )
    .unwrap_or_else(|e| panic!("{name}: {e}"));
    fs::remove_file(&path).unwrap();
    assert_eq!(w.enemies.len(), boot.enemies.len(), "units on {name}");
    for unit in w.enemies.iter() {
        let restored = boot.enemies.get(unit.key()).unwrap().clone();
        assert_eq!(unit.health, restored.health, "health on {name}");
        assert_eq!(unit.statuses, restored.statuses, "statuses on {name}");
    }
    let buildings = w
        .tiles
        .iter()
        .map(|t| (t.position, t.block, t.rotation, t.team));
    for (pos, block, rotation, team) in buildings {
        let saved = boot
            .tiles
            .get(&pos)
            .unwrap_or_else(|| panic!("lost {block} at {pos} on {name}"));
        assert_eq!(
            (saved.block, saved.rotation, saved.team),
            (block, rotation, team),
            "{name} at {pos}"
        );
    }
    assert_eq!(w.tiles.len(), boot.tiles.len(), "tiles on {name}");
    boot
}

#[test]
fn checkpoint_accepts_live_routing_and_liquid_module_ranges() {
    let path = PathBuf::from(format!("target/tile-legacy-{}.json", std::process::id()));
    let mut tiles = vec![];
    let mut add = |block, rotation, amount: f32| {
        let pos = (8 << 16) | (5 + 5 * tiles.len() as i32);
        tiles.push(DynamicTile {
            position: pos,
            block,
            rotation,
            team: 1,
            stored_liquid: if amount > 0. { 0 } else { -1 },
            liquid_amount: amount,
            liquid_inventory: if amount > 0. {
                vec![(0, amount)]
            } else {
                vec![]
            },
            ..Default::default()
        });
    };
    for (block, rotation) in [
        (264, 15),
        (265, 7),
        (267, 5),
        (268, 12),
        (269, 8),
        (399, 4),
        (401, 4),
    ] {
        add(block, rotation, 0.);
    }
    add(414, 0, 10000.);
    add(414, 0, 9990.);
    add(289, 0, 0.00008);
    let accepted = 10;
    add(414, 0, 10001.);
    add(286, 0, 3001.);
    add(257, 4, 0.);
    add(264, 16, 0.);
    add(399, 5, 0.);
    fs::write(&path, serde_json::to_vec(&tiles).unwrap()).unwrap();
    let restored = load_tiles(&path, Some((96, 96))).unwrap();
    fs::remove_file(path).unwrap();
    for (i, t) in tiles.iter().enumerate() {
        let live = restored.tiles.get(&t.position);
        assert_eq!(
            live.is_some(),
            i < accepted,
            "{} rot={} amount={}",
            t.block,
            t.rotation,
            t.liquid_amount
        );
        if let Some(live) = live {
            assert_eq!(live.rotation, t.rotation);
            assert_eq!(live.stored_liquid, t.stored_liquid);
            assert_eq!(live.liquid_amount, t.liquid_amount);
        }
    }
}

#[test]
fn only_disabled_derelicts_keep_a_former_owners_unit() {
    use crate::network::{
        units::{carried_body, CRAWLER},
        world::CarriedPayload,
    };
    let template = crate::engine::world_stream::embedded_map_template().unwrap();
    let w = crate::network::wire::bootstrap::fresh_world_from_template(
        &crate::state::game_state::GameState::new(),
        template,
        "maze".into(),
        PathBuf::new(),
    )
    .unwrap();
    let mut unit = carried_body(&w, CRAWLER.unit_type, 1).unwrap();
    unit.id = 421;
    let mut tiles = vec![];
    for (team, enabled, health) in [
        (0, false, 150.),
        (1, true, 200.),
        (0, true, 150.),
        (2, false, 150.),
        (1, true, 201.),
    ] {
        let position = (42 << 16) | (50 + tiles.len() as i32 * 5);
        unit.health = health;
        tiles.push(DynamicTile {
            position,
            block: 380,
            team,
            enabled,
            payload: Some(Box::new(CarriedPayload::Unit(unit.clone()))),
            ..Default::default()
        });
    }
    let path = PathBuf::from(format!("target/ruin-owner-{}.json", std::process::id()));
    fs::write(&path, serde_json::to_vec(&tiles).unwrap()).unwrap();
    let loaded = load_tiles(&path, Some((96, 96))).unwrap();
    fs::remove_file(path).unwrap();
    assert_eq!(loaded.tiles.len(), 2);
    for t in &tiles[..2] {
        let restored = loaded.tiles.get(&t.position).unwrap();
        let Some(CarriedPayload::Unit(u)) = restored.payload.as_deref() else {
            panic!("missing cargo");
        };
        assert_eq!(u.team, 1);
        assert_eq!(u.health, if t.enabled { 200. } else { 150. });
    }
}
