//! Restart and console load share the same map and team restoration path.
use super::*;
use crate::game::content::block_health;
use crate::network::buildings::construction::{block_footprint, dynamic_at};
use crate::network::wire::persistence::apply_loaded_tiles;
use crate::network::world::{register_team_core, team_core_snapshot};

pub(super) fn seed_topology_building(world: &DynamicWorld, position: i32, block: i16, team: u8) {
    let health = block_health(block);
    if (339..=344).contains(&block) {
        register_team_core(
            world,
            team,
            TeamCore {
                position,
                block,
                health,
                max_health: health,
            },
        );
        if team == 1 && team_core_snapshot(world, team).len() == 1 {
            *world.game_state.core_health.write() = health;
        }
    }
    world.tiles.insert(
        position,
        DynamicTile {
            position,
            team,
            block,
            health,
            occupied: block_footprint(world, position, block).unwrap(),
            ..Default::default()
        },
    );
}

fn roundtrip(world: &DynamicWorld) {
    let saved = checkpoint_roundtrip(world, "live-topology");
    // An unrelated game can be running before a console load.
    seed_topology_building(world, (55 << 16) | 95, 341, 5);
    world.game_state.team_items.insert(5, vec![777; 22]);
    apply_loaded_tiles(world, &saved);
    apply_loaded_team_cores(world, &saved);
    apply_loaded_team_items(world, &saved);
    assert!(team_core_snapshot(world, 5).is_empty());
    assert!(!world.game_state.team_items.contains_key(&5));
    assert!(!world.tiles.contains_key(&((55 << 16) | 95)));
}

#[test]
fn all_core_tiers_team_items_and_registration_order_survive_repeated_restart() {
    let (world, _, _, _) = legacy_weapons_test_world();
    for (x, team, block) in [
        (140, 255, 340),
        (110, 1, 344),
        (120, 1, 343),
        (40, 1, 342),
        (80, 1, 341),
        (10, 2, 339),
    ] {
        seed_topology_building(&world, (x << 16) | 60, block, team);
    }
    world.game_state.team_items.insert(2, vec![123; 22]);
    world.game_state.team_items.insert(255, vec![456; 22]);
    for _ in 0..3 {
        roundtrip(&world);
        let main = team_core_snapshot(&world, 1);
        assert_eq!(
            main.iter().map(|c| c.block).collect::<Vec<_>>(),
            [344, 343, 342, 341]
        );
        assert_eq!(*world.game_state.core_health.read(), 30000.);
        assert_eq!(world.core_max_health(), 30000.);
        assert_eq!(world.core_position(), (110 << 16) | 60);
        assert_eq!(world.cores.get(&1).unwrap().position, (110 << 16) | 60);
        assert_eq!(team_core_snapshot(&world, 2)[0].block, 339);
        assert_eq!(team_core_snapshot(&world, 255)[0].block, 340);
        assert_eq!(items_for_team(&world, 2), [123; 22]);
        assert_eq!(items_for_team(&world, 255), [456; 22]);
        assert_eq!(world.strategy.core_order.snapshot(), [2, 255, 1]);
    }
}

#[test]
fn destroyed_map_tiles_and_replaced_centers_stay_absent_over_three_reloads() {
    let (mut world, _, _, _) = legacy_weapons_test_world();
    let origin = (40 << 16) | 40;
    for p in [origin, origin + 1, origin + 65536, origin + 65537] {
        world.base_building_templates.push(BaseBuildingState {
            position: p,
            block: 216,
            team: 1,
            health: block_health(216),
            occupied: vec![p],
            inventory: vec![],
        });
    }
    seed_topology_building(&world, origin, 217, 1);
    roundtrip(&world);
    assert!(world.base_buildings.is_empty());
    assert_eq!(dynamic_at(&world, origin + 1).unwrap().position, origin);
    let removed = world.tiles.remove(&origin).unwrap().1;
    // Cover the old vacant-cell marker, the destruction marker and
    // the health written by legacy decoders for empty tiles.
    for (position, health) in removed.occupied.into_iter().zip([f32::MAX, 0., -1., 0.]) {
        world.tiles.insert(
            position,
            DynamicTile {
                position,
                block: 0,
                health,
                occupied: vec![position],
                ..Default::default()
            },
        );
    }
    for _ in 0..3 {
        roundtrip(&world);
        assert!(world.cores.is_empty());
        assert!(world.base_buildings.is_empty());
        assert_eq!(world.tiles.len(), 4);
        assert!(world.tiles.iter().all(|t| t.block == 0 && t.health == 0.));
        assert!(world.tile_footprint.is_empty());
    }
}

#[test]
fn legacy_overlay_keeps_unedited_map_buildings_and_updates_primary_core_list() {
    let (world, _, _, _) = legacy_weapons_test_world();
    let mut legacy = checkpoint_roundtrip(&world, "legacy-overlay");
    legacy.core_team_order = None;
    legacy.core_health = Some(720.);
    seed_topology_building(&world, (45 << 16) | 45, 339, 1);
    seed_topology_building(&world, (88 << 16) | 88, 216, 2);
    apply_loaded_tiles(&world, &legacy);
    apply_loaded_team_cores(&world, &legacy);
    assert_eq!(team_core_snapshot(&world, 1)[0].health, 720.);
    assert_eq!(world.cores.get(&1).unwrap().health, 720.);
    assert_eq!(world.tiles.len(), 2);
}
