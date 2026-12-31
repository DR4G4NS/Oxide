use super::*;
use crate::{
    engine::{msav_roundtrip::export_msav_world, world_stream},
    network::wire::{
        bootstrap::checkpoint::startup,
        persistence::{checkpoint_rules_json, persist_tiles},
    },
    state::{
        administration::Administration,
        game_state::{GameMode, GameState},
    },
};

#[test]
fn attack_startup_and_checkpoint_restore_separate_markers_from_core_rallies() {
    let w = scenario(3, 18);
    let bytes = export_msav_world(&w).unwrap();
    let dir = std::path::PathBuf::from(format!(
        "target/attack-markers-{}-{}",
        std::process::id(),
        rand::random::<u32>()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let save = dir.join("round.json");
    let admin = Administration::with_file(dir.join("admin.json"));
    let start = || {
        let state = GameState::new();
        state.start_hosting("attack-deployment".into(), GameMode::Attack);
        let template =
            world_stream::replace_map_from_msav(world_stream::embedded_template(), &bytes).unwrap();
        let w = startup(
            &state,
            template,
            "attack-deployment".into(),
            &save,
            Some(&bytes),
            &admin,
        )
        .unwrap();
        let rules = w.wave_rules.read();
        assert!(rules.attack_mode && rules.waves_spawn_at_cores);
        assert_eq!(*w.enemy_spawns.read(), [(8, 11), (106, 65)]);
        assert_eq!(console_spawns(&w, &rules), [(8, 11), (106, 65), (92, 83)]);
        drop(rules);
        w
    };
    let fresh = start();
    let (x, y) = {
        let point = fresh.building_commands.get(&RED).unwrap();
        (point.target_x, point.target_y)
    };
    assert_eq!((x, y), (498.25, 411.5));
    for rally in [None, Some((90.25, 400.75))] {
        fresh.building_commands.remove(&RED);
        if let Some((target_x, target_y)) = rally {
            fresh.building_commands.insert(
                RED,
                BuildingCommand {
                    position: RED,
                    target_x,
                    target_y,
                },
            );
        }
        persist_tiles(
            &save,
            &fresh.tiles,
            &fresh.game_state,
            &fresh.enemies,
            &fresh.base_buildings,
            &fresh.player_profiles,
            &fresh.building_commands,
            &fresh.unit_orders,
            &fresh.team_build_plans.read(),
            &fresh,
            &fresh.logic_flags,
            &fresh.puddles,
            checkpoint_rules_json(&fresh),
        )
        .unwrap();
        let restored = start();
        let actual = restored
            .building_commands
            .get(&RED)
            .map(|p| (p.target_x, p.target_y));
        assert_eq!(actual, rally);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn attack_mode_adds_enemy_cores_as_spawn_points() {
    // SOL-006. Both player cores and ordinary wave team buildings are
    // excluded. Repeated reads and core captures cannot leak a marker.
    let w = scenario(2, 18);
    place(&w, (90 << 16) | 37, 350, 2);
    let console = || console_spawns(&w, &w.wave_rules.read());
    for _ in 0..2 {
        let points = console();
        assert_eq!(points, [(8, 11), (106, 65), (92, 83)]);
        assert!(!points.contains(&(17, 34)));
        assert!(!points.contains(&(90, 37)));
    }
    crate::network::world::unregister_team_core(&w, 2, RED).unwrap();
    assert_eq!(console(), [(8, 11), (106, 65)]);
    assert_eq!(*w.enemy_spawns.read(), [(8, 11), (106, 65)]);
}
