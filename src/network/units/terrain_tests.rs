use super::authority_tests::authority_world;
use super::*;
use crate::game::unit_types::{unit_stats, UNIT_COUNT};
use crate::network::codec::Writes;
use crate::network::combat::{terrain_drag, terrain_speed};

fn unit(kind: i16) -> EnemyUnit {
    let stats = unit_stats(kind).unwrap();
    EnemyUnit {
        unit_type: kind,
        entity_class: stats.entity_class,
        id: 7100 + i32::from(kind),
        team: 1,
        x: 128.0,
        y: 128.0,
        health: stats.health,
        move_speed: stats.speed,
        status_effect: -1,
        ..Default::default()
    }
}

fn save(name: &str, data: Vec<u8>) {
    if let Some(dir) = std::env::var_os("OXIDE_TERRAIN_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join(name), data).unwrap();
    }
}

#[test]
fn terrain_movement_matches_all_entities_and_elevation_thresholds() {
    let mut world = authority_world();
    let mut data = vec![];
    let mut count = 0;
    for floor in [
        21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 33, 42, 58, 59, 74, 75,
    ] {
        world.floors.fill(floor);
        for kind in 0..UNIT_COUNT as i16 {
            let mut u = unit(kind);
            for elevation in [0.0, 0.0005, 0.001, 0.089, 0.09, 0.5, 1.0] {
                u.elevation = elevation;
                let speed = terrain_speed(&world, &u);
                let drag = terrain_drag(&world, &u);
                assert!(speed.is_finite() && speed >= 0.0);
                assert!(drag > 0.0 && drag <= 1.0);
                if floor == 74 {
                    assert_eq!(drag, if elevation < 0.001 { 0.35 } else { 1.0 });
                }
                if kind == 25 {
                    let factor = if (25..=27).contains(&floor) && elevation < 0.09 {
                        1.0
                    } else {
                        1.3
                    };
                    assert_eq!(speed, u.move_speed * factor);
                }
                data.write_f(speed).unwrap();
                data.write_f(drag).unwrap();
                data.write_bool(unit_is_grounded(elevation) && unit_stats(kind).unwrap().can_drown)
                    .unwrap();
                count += 1;
            }
        }
    }
    assert_eq!(count, 7840);
    save("terrain-speed.bin", data);
}

#[test]
fn live_floor_overrides_and_covered_tiles_affect_speed_drag_and_status_together() {
    let world = authority_world();
    let u = unit(0);
    let pos = (16 << 16) | 16;
    let origin = pos - 1;
    world.game_state.extras.floor_overrides.insert(pos, 74);
    assert_eq!(terrain_speed(&world, &u), u.move_speed * 0.9);
    assert_eq!(terrain_drag(&world, &u), 0.35);
    world.tile_footprint.insert(pos, origin);
    world.tiles.insert(
        origin,
        crate::network::world::DynamicTile {
            position: origin,
            health: 100.0,
            block: 239,
            occupied: vec![origin, pos],
            ..Default::default()
        },
    );
    assert_eq!(terrain_speed(&world, &u), u.move_speed);
    assert_eq!(terrain_drag(&world, &u), 1.0);
    world.game_state.extras.floor_overrides.insert(pos, 21);
    assert_eq!(floor_id_under_unit(&world, u.x, u.y), 0);
    world.tiles.remove(&origin);
    world.tile_footprint.remove(&pos);
    assert_eq!(floor_id_under_unit(&world, u.x, u.y), 21);
    assert_eq!(terrain_speed(&world, &u), u.move_speed * 0.2);
}

#[test]
fn shoreline_contacts_include_treads_legs_and_large_mechs() {
    use crate::network::{combat::simulate_drowning, outbound::NOOP};
    let mut world = authority_world();
    let mut data = vec![];
    let mut count = 0;
    for radius in [-1, 0, 1, 2, 3, 4, 6, 8, 12] {
        for y in 0..world.height {
            for x in 0..world.width {
                world.floors[(y * world.width + x) as usize] =
                    if x <= 16 + radius { 21 } else { 33 };
            }
        }
        for kind in [
            0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 20, 25, 38, 39, 40, 41, 42, 43, 44,
            45, 47, 48, 49, 56, 57,
        ] {
            for rotation in [0.0, 45.0, 90.0] {
                let mut u = unit(kind);
                if kind == 20 {
                    u.elevation = 1.0;
                }
                if kind >= 56 {
                    u.x += 0.2;
                    u.velocity_x = 0.2;
                }
                u.rotation = rotation;
                tick_unit_statuses_with_floor(&mut u, &world, 1.0);
                let id = u.id;
                world.enemies.insert(id, u);
                simulate_drowning(&world, &NOOP, 1.0);
                let (_, current) = world.enemies.remove(&id).unwrap();
                if radius < 0 || matches!(kind, 20 | 25 | 49) {
                    assert_eq!(current.drown_progress, 0.0);
                } else if radius == 12 || kind == 0 {
                    assert!(current.drown_progress > 0.0, "unit {kind}");
                }
                data.write_f(current.drown_progress).unwrap();
                data.write_f(terrain_speed(&world, &current)).unwrap();
                world.unregister_unit_group(id);
                assert!(world.game_state.extras.ground_contacts.is_empty());
                count += 1;
            }
        }
    }
    assert_eq!(count, 810);
    save("shoreline.bin", data);
}

#[test]
fn recovery_while_lifting_and_drowning_remove_unit_on_the_exact_tick() {
    use crate::network::{combat::simulate_drowning, outbound::NOOP};
    let mut world = authority_world();
    let mut data = vec![];
    for (floor, death) in [
        (21, 200),
        (24, 200),
        (28, 230),
        (29, 150),
        (30, 230),
        (59, 200),
    ] {
        let u = unit(0);
        let id = u.id;
        world.enemies.insert(id, u);
        world.floors.fill(floor);
        let mut tick_of_death = None;
        for tick in 1..=480 {
            let dry = (81..=120).contains(&tick);
            let lift = (161..=200).contains(&tick);
            world.floors[16 * world.width as usize + 16] = if dry { 33 } else { floor };
            if let Some(mut u) = world.enemies.get_mut(&id) {
                u.elevation = if lift { 0.001 } else { 0.0 };
            }
            simulate_drowning(&world, &NOOP, 1.0);
            let progress = world.enemies.get(&id).map(|u| u.drown_progress);
            if progress.is_none() {
                tick_of_death.get_or_insert(tick);
            }
            if tick == 120 || tick == 200 {
                assert_eq!(progress, Some(0.0));
            }
            data.write_f(progress.unwrap_or(-1.0)).unwrap();
        }
        assert_eq!(tick_of_death, Some(200 + death));
    }
    save("drown.bin", data);
}

#[test]
fn walkers_cross_two_channels_with_seeded_stride_phases() {
    use crate::network::{combat::simulate_drowning, outbound::NOOP};
    let mut world = authority_world();
    let mut data = vec![];
    for y in 0..world.height {
        for x in 0..world.width {
            world.floors[(y * world.width + x) as usize] = match x {
                13..=16 => 21,
                19..=24 => 29,
                _ => 33,
            };
        }
    }
    for kind in [9, 11, 12, 13, 14, 43, 44, 45, 47, 48] {
        let mut u = unit(kind);
        let id = u.id;
        u.x = 80.0;
        u.y = 128.0;
        world.enemies.insert(id, u);
        let mut peak = 0.0f32;
        for tick in 0..480 {
            if tick > 0 {
                let mut u = world.enemies.get_mut(&id).unwrap();
                u.x += 0.25;
                u.velocity_x = 0.25;
            }
            simulate_drowning(&world, &NOOP, 1.0);
            let progress = world.enemies.get(&id).unwrap().drown_progress;
            peak = peak.max(progress);
            let state = world.game_state.extras.ground_contacts.get(&id).unwrap();
            data.write_f(progress).unwrap();
            data.write_f(state.distance).unwrap();
            data.write_s(state.deep_floor).unwrap();
            for &(x, y) in &state.feet {
                data.write_f(x).unwrap();
                data.write_f(y).unwrap();
            }
        }
        if matches!(kind, 11 | 12 | 43 | 44) {
            assert!(peak > 0.0, "walker {kind} never left shore");
        }
        world.enemies.remove(&id);
        world.unregister_unit_group(id);
    }
    save("stride.bin", data);
}
