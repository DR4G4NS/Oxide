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
    let state = GameState {
        simulation_version: w.game_state.simulation_version,
        ..GameState::new()
    };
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
    assert_eq!(
        boot.game_state.simulation_version, w.game_state.simulation_version,
        "profile on {name}"
    );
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
    let grid = |world: &DynamicWorld| {
        crate::network::economy::power_role_vertices(world)
            .into_iter()
            .map(|(tile, _)| tile.position)
            .collect::<Vec<_>>()
    };
    assert_eq!(grid(w), grid(&boot), "power grid order on {name}");
    boot
}

#[test]
fn legacy_regen_time_is_independent_of_ammo_limits() {
    let path = PathBuf::from(format!("target/tile-clock-{}.json", std::process::id()));
    let mut tiles = Vec::new();
    for (block, ammo_units) in [
        (253, 1412.6587),
        (253, 10_000.),
        (349, 1000.),
        (253, -0.01),
        (349, 1000.1),
        (249, 1412.6587),
    ] {
        let position = (8 << 16) | (5 + 5 * tiles.len() as i32);
        tiles.push(DynamicTile {
            position,
            block,
            team: 1,
            ammo_units,
            ..Default::default()
        });
    }
    fs::write(&path, serde_json::to_vec(&tiles).unwrap()).unwrap();
    let saved = load_tiles(&path, Some((48, 48))).unwrap();
    fs::remove_file(path).unwrap();
    for (i, tile) in tiles.iter().enumerate() {
        let live = saved.tiles.get(&tile.position).map(|t| t.ammo_units);
        assert_eq!(live, (i < 3).then_some(tile.ammo_units));
    }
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

/// Old JSON used a list of damaged map origins alongside its tile overlay.
/// Decode from disk so the compatibility path cannot silently switch to
/// the complete-topology format of a newly written checkpoint.
pub(crate) fn base_overlay(
    version: u8,
    size: (i32, i32),
    damage: &[(i32, f32)],
    tiles: &[DynamicTile],
) -> std::io::Result<crate::network::world::LoadedWorld> {
    use crate::network::world::PersistedBaseBuildingHealth;
    let health: Vec<_> = damage
        .iter()
        .map(|&(position, health)| PersistedBaseBuildingHealth { position, health })
        .collect();
    let path = PathBuf::from(format!("target/base-health-{}.json", std::process::id()));
    fs::write(
        &path,
        serde_json::to_vec(&serde_json::json!({
            "version": version, "map_name": "legacy", "tiles": tiles, "core_items": [0,0],
            "base_building_health": health,
        }))?,
    )?;
    let result = load_tiles(&path, Some(size));
    fs::remove_file(path)?;
    result
}

#[test]
fn legacy_damage_updates_the_live_copy_until_a_replacement_or_removal_takes_precedence() {
    use crate::network::{buildings::construction::dynamic_at, world::BaseBuildingState};
    let p = (8 << 16) | 12;
    let template = crate::engine::world_stream::embedded_map_template().unwrap();
    let mut w = crate::network::wire::bootstrap::fresh_world_from_template(
        &crate::state::game_state::GameState::new(),
        template,
        "maze".into(),
        PathBuf::new(),
    )
    .unwrap();
    let base = w.base_building_templates.len();
    for version in 1..=15 {
        w.base_building_templates.truncate(base);
        let mut tiles = Vec::new();
        for position in p..p + 5 {
            w.base_building_templates.push(BaseBuildingState {
                position,
                block: 216,
                team: 1,
                health: 320.,
                occupied: vec![position],
                inventory: vec![],
            });
            let tile = DynamicTile {
                position,
                block: 216,
                team: 1,
                health: 320.,
                occupied: vec![position],
                config: vec![0],
                ..Default::default()
            };
            w.tiles.insert(position, tile.clone());
            tiles.push(tile);
        }
        tiles[1].health = 127.;
        tiles[2].block = 218;
        tiles[2].health = 83.;
        tiles[3].block = 0;
        tiles[3].health = 0.;
        let overlay = base_overlay(
            version,
            (w.width, w.height),
            &[
                (p, 41.5),
                (p + 1, 62.),
                (p + 2, 3.),
                (p + 3, 4.),
                (p + 4, 500.),
            ],
            &tiles[1..4],
        )
        .unwrap();
        super::apply_loaded_tiles(&w, &overlay);
        for (id, pos, hp) in [
            (216, p, 41.5),
            (216, p + 1, 127.),
            (218, p + 2, 83.),
            (216, p + 4, 320.),
        ] {
            let t = dynamic_at(&w, pos).unwrap();
            assert_eq!((t.block, t.health), (id, hp), "v{version} at {pos}");
        }
        assert!(!w.base_buildings.contains_key(&(p + 2)));
        assert!(!w.base_buildings.contains_key(&(p + 3)));
        assert_eq!(w.tiles.get(&(p + 3)).unwrap().block, 0);
        let path = checkpoint(&w);
        let current = load_tiles(&path, Some((w.width, w.height))).unwrap();
        fs::remove_file(path).unwrap();
        assert!(current.core_team_order.is_some());
        super::apply_loaded_tiles(&w, &current);
        assert_eq!(w.tiles.get(&p).unwrap().health, 41.5);
        assert_eq!(w.tiles.get(&(p + 1)).unwrap().health, 127.);
    }
}

#[test]
fn damaged_map_entries_can_span_a_large_world_but_cannot_repeat_unboundedly() {
    let mut damage: Vec<_> = (0..4097)
        .map(|n| (((n / 65) << 16) | (n % 65), 32.))
        .collect();
    let full = base_overlay(15, (65, 65), &damage, &[]).unwrap();
    assert_eq!(full.base_building_health.len(), 4097);
    damage.push(damage[0]);
    assert!(base_overlay(15, (65, 65), &damage, &[]).is_err());
    damage.pop();
    assert!(base_overlay(15, (64, 64), &damage, &[]).is_err());
}

#[test]
fn legacy_angle_and_heat_limits_follow_the_building_kind() {
    for (block, low, high) in [
        (271, -5., 365.),
        (384, 0., 359.999),
        (418, 0., 1000.),
        (206, 0., 4000.),
        (207, 0., 4000.),
        (208, 0., 4000.),
    ] {
        let accept = |mass_driver_rotation| {
            super::valid_angle_or_heat(&DynamicTile {
                block,
                mass_driver_rotation,
                ..Default::default()
            })
        };
        assert!(accept(low) && accept(high));
        assert!(!accept(low - 0.5));
        for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(!accept(invalid));
        }
        if !matches!(block, 206..=208) {
            assert!(!accept(high + 0.5));
        }
    }
}
