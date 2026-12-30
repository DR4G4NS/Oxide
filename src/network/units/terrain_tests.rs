use super::authority_tests::authority_world;
use super::*;
use crate::game::unit_types::{unit_stats, UNIT_COUNT};
use crate::network::codec::Writes;
use crate::network::combat::{terrain_drag, terrain_speed};
use crate::network::world::DynamicTile;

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
fn movement_uses_only_exposed_modifiers_in_both_map_indexes() {
    use crate::game::content::{floor_drag_multiplier, BLOCK_COUNT};
    use crate::network::{combat::effective_unit_speed_on_floor, world::BaseBuildingState};
    let mut world = authority_world();
    let pos = (16 << 16) | 16;
    let base = BaseBuildingState {
        position: pos,
        block: 239,
        team: 1,
        health: 100.,
        occupied: vec![pos],
        inventory: vec![],
    };
    world.base_buildings.insert(pos, base.clone());
    for indexed in [false, true] {
        if indexed {
            world.strategy.base_origins = Some(crate::network::combat::enemy::base_origins(
                std::slice::from_ref(&base),
            ));
        }
        for covered in [true, false] {
            if covered {
                world.tiles.remove(&pos);
            } else {
                world.tiles.insert(
                    pos,
                    DynamicTile {
                        position: pos,
                        ..Default::default()
                    },
                );
            }
            for floor in 0..BLOCK_COUNT as i16 {
                world.game_state.extras.floor_overrides.insert(pos, floor);
                let expected = if covered { 0 } else { floor };
                assert_eq!(floor_id_under_unit(&world, 128., 128.), expected);
                let resolved = terrain::movement_floor(&world, 128., 128.);
                assert_eq!(
                    floor_drag_multiplier(resolved),
                    floor_drag_multiplier(expected)
                );
                for kind in 0..UNIT_COUNT as i16 {
                    let u = unit(kind);
                    assert_eq!(
                        effective_unit_speed_on_floor(&u, Some(resolved)),
                        effective_unit_speed_on_floor(&u, Some(expected)),
                        "unit {kind}, floor {floor}, covered {covered}"
                    );
                }
            }
        }
    }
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

#[test]
fn unit_contact_sweeps_corners_open_doors_shores_cliffs_and_world_edges() {
    let mut world = authority_world();
    world.floors.fill(33);
    world.tile_data.resize(1600, 0);
    let mut data = Vec::new();
    let sites = [
        (9, 10, 33, 216, 0, false),
        (9, 11, 33, 216, 0, false),
        (10, 10, 33, 216, 0, false),
        (12, 10, 33, 228, 0, false),
        (12, 12, 33, 228, 0, true),
        (15, 10, 33, 80, 1, false),
        (16, 10, 33, 80, 0, false),
        (19, 10, 21, 0, 0, false),
        (20, 10, 21, 0, 0, false),
        (21, 10, 22, 0, 0, false),
        (22, 10, 22, 257, 0, false),
        (23, 10, 21, 216, 0, false),
        (25, 10, 31, 0, 0, false),
    ];
    data.write_i(sites.len() as i32).unwrap();
    for (x, y, floor, block, dark, door_open) in sites {
        let index = (x + y * 40) as usize;
        let position = (x << 16) | y;
        world.floors[index] = floor;
        world.tile_data[index] = dark;
        if matches!(block, 0 | 80) {
            world.base_blocks[index] = block
        } else {
            world.tiles.insert(
                position,
                DynamicTile {
                    position,
                    block,
                    door_open,
                    ..Default::default()
                },
            );
        }
        data.write_i(position).unwrap();
        data.write_s(floor).unwrap();
        data.write_s(block).unwrap();
        data.write_b(dark).unwrap();
        data.write_bool(door_open).unwrap();
    }
    let starts = [
        (64., 80.),
        (65.3, 73.),
        (69., 86.),
        (73.4, 75.5),
        (72., 80.),
        (81., 88.),
        (88., 80.),
        (88., 96.),
        (112., 80.),
        (136., 80.),
        (160., 80.),
        (174., 80.),
        (198., 79.7),
        (0., 0.),
        (312., 312.),
        (63.95, 64.35),
    ];
    let deltas = [
        (0.00005, 0.),
        (0.018, 0.5),
        (1., 0.),
        (1.005, -2.396),
        (11.725, 13.25),
        (-5.75, 0.),
        (-12., -11.375),
        (22., 0.),
    ];
    let heights = [0., 0.089, 0.09, 1.];
    let count = UNIT_COUNT * starts.len() * deltas.len() * heights.len();
    data.write_i(count as i32).unwrap();
    let mut blocked = 0;
    for kind in 0..UNIT_COUNT as i16 {
        let mut u = unit(kind);
        for elevation in heights {
            u.elevation = elevation;
            for (x, y) in starts {
                u.x = x;
                u.y = y;
                for (dx, dy) in deltas {
                    let (nx, ny) = collision::slide(&world, &u, dx, dy);
                    assert!(nx.is_finite() && ny.is_finite());
                    if (nx - x - dx).abs() > 0.5 || (ny - y - dy).abs() > 0.5 {
                        blocked += 1;
                    }
                    data.write_s(kind).unwrap();
                    for v in [x, y, elevation, dx, dy, nx, ny] {
                        data.write_f(v).unwrap();
                    }
                }
            }
        }
    }
    assert!(blocked > 500);
    save("unit-contact.bin", data);
}

#[test]
fn mech_feet_follow_commanded_walks_without_turning_on_external_displacements() {
    use crate::{
        engine::save_io::{read_unit_write_preamble, write_unit_entity_body},
        network::wire::encode::write_unit_sync,
    };
    let world = authority_world();
    let mut data = vec![];
    let mut changes = 0;
    let mut total = 0;
    for kind in 0..70 {
        let Some(stats) = unit_stats(kind).filter(|s| s.mech) else {
            continue;
        };
        let id = spawn_unit_world(&world, kind, 1, 160., 160., 137.).unwrap();
        data.write_s(kind).unwrap();
        collision::sample_motion(&world, 1.);
        for tick in 0..960usize {
            let dt = [0.25, 1., 1.25, 0.5, 1.75, 2.][tick % 6];
            let walking = tick % 7 != 1 && tick % 7 != 4;
            let magnitude = [0., 0.0625, 0.25, 0.5, 1., 4., 6.][tick % 7];
            let angle = (tick * 7 % 360) as f32;
            let (dx, dy) = crate::game::offset_degrees(angle, magnitude);
            let prior = {
                let mut u = world.enemies.get_mut(&id).unwrap();
                if walking {
                    steering::walked(&world, &u);
                }
                u.rotation = (tick * 13 % 360) as f32;
                u.x += dx;
                u.y += dy;
                u.mech_base_rotation.unwrap()
            };
            collision::sample_motion(&world, dt);
            let (dx, dy) = collision::displacement(&world, id);
            let u = world.enemies.get(&id).unwrap().clone();
            data.write_bool(walking).unwrap();
            for v in [dt, u.rotation, dx, dy] {
                data.write_f(v).unwrap();
            }
            let body = write_unit_entity_body(&u, stats.entity_class, None).unwrap();
            let mut bytes = std::io::Cursor::new(body);
            let base = read_unit_write_preamble(&mut bytes, stats.entity_class)
                .unwrap()
                .mech_base_rotation;
            assert_eq!(base, u.mech_base_rotation);
            let mut sync = vec![];
            write_unit_sync(&mut sync, None, &u, 8., 10., None, None).unwrap();
            let start = 9 + usize::from(sync[0]) * 4;
            assert_eq!(&sync[start..start + 4], &base.unwrap().to_be_bytes());
            data.write_f(base.unwrap()).unwrap();
            if !walking {
                assert_eq!(base, Some(prior));
            }
            changes += usize::from(base != Some(prior));
            total += 1;
        }
        world.enemies.remove(&id);
    }
    eprintln!("legs ticks={total} changes={changes}");
    assert_eq!(total, 9600);
    assert!(changes > 4500);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("mech-feet.bin"), data).unwrap();
    }
}

#[test]
fn command_waypoints_preserve_inertia_brake_and_finish_in_order() {
    let mut data = Vec::new();
    let mut cases = 0;
    let mut finishes = 0;
    for kind in 0..UNIT_COUNT as i16 {
        let Some(stats) =
            unit_stats(kind).filter(|s| s.command_ai && s.commands & 1 != 0 && !s.internal)
        else {
            continue;
        };
        let mut world = authority_world();
        let floor = if stats.water_move { 22 } else { 33 };
        world.floors.fill(floor);
        for route in 0..if stats.water_move || stats.can_boost {
            3
        } else {
            2
        } {
            // A large ship can keep circling a point inside its turning radius.
            // Follow the full arc and also check an unobstructed straight course.
            let rotation = if route == 2 { 0. } else { 137. };
            let ticks = if stats.water_move && route == 0 {
                3840
            } else {
                960
            };
            let id = spawn_unit_world(&world, kind, 1, 160., 160., rotation).unwrap();
            let mut order = fresh_command_order(id, 0);
            let boost = route == 2 && stats.can_boost;
            if boost {
                world.enemies.get_mut(&id).unwrap().elevation = 1.;
                order.stances = 1 << 5;
            }
            data.write_bool(boost).unwrap();
            let points = if route == 0 {
                [(204., 184.), (216., 115.), (110., 142.)]
            } else if route == 2 {
                [(188.5, 160.), (220.25, 160.), (274.25, 160.)]
            } else {
                [(105.5, 180.75), (128., 243.), (211.25, 204.75)]
            };
            order.target_x = Some(points[0].0);
            order.target_y = Some(points[0].1);
            for (x, y) in &points[1..] {
                order.queue.push(UnitOrderTarget {
                    kind: 0,
                    id: -1,
                    x: *x,
                    y: *y,
                });
            }
            world.unit_orders.insert(id, order);
            data.write_s(kind).unwrap();
            data.write_i(id).unwrap();
            data.write_s(floor).unwrap();
            data.write_f(rotation).unwrap();
            data.write_i(ticks as i32).unwrap();
            for (x, y) in points {
                data.write_f(x).unwrap();
                data.write_f(y).unwrap();
            }
            let mut clock = 1000.;
            let mut remaining = 3;
            for tick in 0..ticks {
                let dt = if route == 0 {
                    1.
                } else {
                    [0.25, 1., 1.25, 0.5, 1.75, 2.][tick % 6]
                };
                clock += dt;
                *world.game_state.simulation_time.write() = clock;
                let mut u = world.enemies.get(&id).unwrap().clone();
                if kind == 0 && route == 0 {
                    crate::network::simulation::simulate_allied_units(
                        &world,
                        &crate::network::outbound::NOOP,
                        dt,
                    );
                } else if !apply_ordered_unit_movement(&world, &u, dt) {
                    unit_orders::waypoint::idle(&world, &mut u, dt);
                }
                let next = world.unit_orders.get(&id).map_or(0, |o| {
                    i32::from(unit_order_has_active_rts_target(&o)) + o.queue.len() as i32
                });
                assert!((remaining - 1..=remaining).contains(&next));
                remaining = next;
                let u = world.enemies.get(&id).unwrap();
                for v in [dt, u.x, u.y, u.velocity_x, u.velocity_y, u.rotation] {
                    assert!(v.is_finite());
                    data.write_f(v).unwrap();
                }
                data.write_i(next).unwrap();
            }
            finishes += i32::from(remaining == 0);
            cases += 1;
            world.enemies.remove(&id);
        }
    }
    eprintln!("waypoints cases={cases} finishes={finishes}");
    assert_eq!((cases, finishes), (124, 120));
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("waypoints.bin"), data).unwrap();
    }
}

#[test]
fn command_flow_around_barriers_matches_steering_and_order_completion() {
    run_flow(false);
}

#[test]
fn logic_flow_follows_barriers_and_retains_its_destination() {
    run_flow(true);
}

fn run_flow(logic: bool) {
    let mut data = vec![];
    let mut routes = 0;
    let mut finishes = 0;
    for kind in 0..UNIT_COUNT as i16 {
        let Some(s) = unit_stats(kind).filter(|s| {
            s.command_ai
                && s.commands & 1 != 0
                && !s.internal
                && if logic {
                    s.logic_controllable
                } else {
                    !crate::game::content::unit_movement(kind).flying
                }
        }) else {
            continue;
        };
        for scenario in 0..if logic { 3 } else { 6 } {
            let mut world = authority_world();
            let floor = if s.water_move { 22 } else { 33 };
            world.floors.fill(floor);
            let mut walls = vec![];
            let (a, b) = match scenario {
                0 => {
                    walls.extend((12..=21).map(|y| (18, y)));
                    ((72., 151.5), (235.25, 153.))
                }
                1 => {
                    walls.extend((15..=24).map(|x| (x, 18)));
                    ((147., 225.), (175., 70.))
                }
                2 => {
                    walls.extend((9..=26).map(|y| (21, y)));
                    ((253., 128.), (68., 150.))
                }
                3 => {
                    walls.extend((14..=26).map(|y| (18, y)));
                    walls.extend((9..18).map(|x| (x, 14)));
                    ((96., 156.), (230., 173.))
                }
                4 => {
                    walls.extend((5..=16).map(|y| (14, y)));
                    walls.extend((15..=28).map(|y| (24, y)));
                    ((50., 74.), (266., 202.))
                }
                _ => {
                    walls.extend((12..=21).map(|y| (24, y)));
                    ((56., 170.), (243., 174.))
                }
            };
            let id = spawn_unit_world(&world, kind, 1, a.0, a.1, 137.).unwrap();
            routes += 1;
            data.write_s(kind).unwrap();
            data.write_i(id).unwrap();
            data.write_s(floor).unwrap();
            data.write_i(scenario).unwrap();
            for v in [a.0, a.1, b.0, b.1] {
                data.write_f(v).unwrap();
            }
            data.write_i(walls.len() as i32).unwrap();
            for (x, y) in walls {
                let pos = (x << 16) | y;
                data.write_i(pos).unwrap();
                world.tiles.insert(
                    pos,
                    DynamicTile {
                        position: pos,
                        block: 216,
                        team: 1,
                        enabled: true,
                        ..Default::default()
                    },
                );
            }
            let mut order = fresh_command_order(id, 0);
            order.target_x = Some(b.0);
            order.target_y = Some(b.1);
            if logic {
                order.logic_control = crate::network::world::logic_control::PATHFIND;
                world.enemies.get_mut(&id).unwrap().authority = UnitAuthority::Logic {
                    processor_pos: (1 << 16) | 1,
                    processor_generation: 0,
                    remaining_ticks: 600.,
                };
            }
            world.unit_orders.insert(id, order);
            let mut done = false;
            let duration = if logic { 540 } else { 840 };
            data.write_i(duration).unwrap();
            crate::network::buildings::construction::index_world(&mut world);
            for tick in 1..=duration {
                world
                    .game_state
                    .world_ticks
                    .store(tick as u64, Ordering::Relaxed);
                *world.game_state.simulation_time.write() = 1000. + tick as f32;
                let mut u = world.enemies.get(&id).unwrap().clone();
                if logic {
                    assert!(update_logic_controller(
                        &world,
                        &crate::network::outbound::NOOP,
                        &u,
                        1.,
                        Some(1000. + tick as f32),
                        &mut terrain::LandingPass::default()
                    ));
                } else if !apply_ordered_unit_movement(&world, &u, 1.) {
                    unit_orders::waypoint::idle(&world, &mut u, 1.);
                }
                done = world
                    .unit_orders
                    .get(&id)
                    .is_none_or(|o| o.target_x.is_none());
                let u = world.enemies.get(&id).unwrap();
                for v in [u.x, u.y, u.velocity_x, u.velocity_y, u.rotation] {
                    assert!(v.is_finite());
                    data.write_f(v).unwrap();
                }
                data.write_bool(done).unwrap();
            }
            finishes += i32::from(done);
        }
    }
    assert_eq!(
        (routes, finishes),
        if logic { (165, 0) } else { (228, 227) }
    );
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join(if logic {
                "logic-routes.bin"
            } else {
                "flow-routes.bin"
            }),
            data,
        )
        .unwrap();
    }
}

#[test]
fn logic_auto_path_uses_core_fields_and_wave_exclusion_radius() {
    use crate::network::world::{logic_control, register_team_core, TeamCore};
    let mut data = Vec::new();
    let mut total = 0;
    for kind in [
        0, 3, 5, 10, 11, 13, 15, 17, 20, 21, 25, 28, 31, 38, 40, 43, 49, 50, 52,
    ] {
        let s = unit_stats(kind).unwrap();
        for mode in 0..if kind == 5 { 6 } else { 5 } {
            let mut world = authority_world();
            let floor = if s.water_move { 22 } else { 33 };
            world.floors.fill(floor);
            let waves = mode >= 2;
            world.wave_rules.write().waves_enabled = waves;
            world.wave_rules.write().drop_zone_radius = 12.;
            if waves {
                world.enemy_spawns.write().push((30, 11));
            }
            let mut tiles = vec![(1, 1, 432, 1), (3, 35, 339, 1)];
            tiles.extend((6..=22).map(|y| (16, y, 216, 1)));
            if mode != 3 {
                tiles.push((31, 19, 339, 2))
            }
            if mode == 1 {
                tiles.push((25, 30, 339, 2))
            }
            let x = match mode {
                4 => 142.,
                5 => 130.,
                _ => 40.,
            };
            let y = 136.;
            let id = spawn_unit_world(&world, kind, 1, x, y, 137.).unwrap();
            data.write_s(kind).unwrap();
            data.write_i(id).unwrap();
            data.write_s(floor).unwrap();
            data.write_i(mode).unwrap();
            data.write_f(x).unwrap();
            data.write_f(y).unwrap();
            data.write_i(tiles.len() as i32).unwrap();
            for (x, y, block, team) in tiles {
                let position = (x << 16) | y;
                data.write_i(position).unwrap();
                data.write_s(block).unwrap();
                data.write_b(team).unwrap();
                let occupied = crate::network::buildings::construction::block_footprint(
                    &world, position, block,
                )
                .unwrap();
                for p in &occupied {
                    world.tile_footprint.insert(*p, position);
                }
                let health = if block == 339 { 1100. } else { 320. };
                if block == 339 {
                    register_team_core(
                        &world,
                        team,
                        TeamCore {
                            position,
                            block,
                            health,
                            max_health: health,
                        },
                    );
                }
                world.tiles.insert(
                    position,
                    DynamicTile {
                        position,
                        block,
                        team,
                        health,
                        occupied,
                        ..Default::default()
                    },
                );
            }
            let mut order = fresh_command_order(id, 0);
            order.logic_control = logic_control::AUTO_PATHFIND;
            world.unit_orders.insert(id, order);
            world.enemies.get_mut(&id).unwrap().authority = UnitAuthority::Logic {
                processor_pos: (1 << 16) | 1,
                processor_generation: 0,
                remaining_ticks: 600.,
            };
            for tick in 1..=540 {
                let u = world.enemies.get(&id).unwrap().clone();
                assert!(update_logic_controller(
                    &world,
                    &crate::network::outbound::NOOP,
                    &u,
                    1.,
                    Some(1000. + tick as f32),
                    &mut terrain::LandingPass::default()
                ));
                if s.can_boost {
                    crate::network::simulation::simulate_unit_elevation(&world, 1.);
                }
                let u = world.enemies.get(&id).unwrap();
                for v in [
                    u.x,
                    u.y,
                    u.velocity_x,
                    u.velocity_y,
                    u.rotation,
                    u.elevation,
                ] {
                    assert!(v.is_finite());
                    data.write_f(v).unwrap();
                }
                total += 1;
            }
        }
    }
    assert_eq!(total, 51840);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("auto-path.bin"), data).unwrap();
    }
}
#[test]
fn boost_landing_respects_occupied_hitboxes_and_solid_ground() {
    let mut data = Vec::new();
    let mut count = 0;
    let mut rises = 0;
    for kind in 5..=8 {
        let mut world = authority_world();
        world.floors.fill(33);
        let pos = (16 << 16) | 16;
        let pilot = unit(kind);
        let id = pilot.id;
        world.enemies.insert(id, pilot);
        world.unit_orders.insert(id, fresh_command_order(id, 0));
        for blocker in [0, 4, 11] {
            let mut other = unit(blocker);
            let oid = other.id;
            let width = crate::network::combat::unit_hit_size(kind) * 0.7;
            let radius = (crate::network::combat::unit_hit_size(blocker) + width) / 2.;
            for delta in [
                (-radius, 0.),
                (-radius + 0.01, 0.),
                (radius, 0.),
                (radius - 0.01, 0.),
                (radius + 0.01, 0.),
                (0., radius - 0.01),
                (0., -radius),
                (0., 0.),
            ] {
                other.x = 128. + delta.0;
                other.y = 128. + delta.1;
                for h in [0., 0.0005, 0.001, 0.5, 1.] {
                    other.elevation = h;
                    world.enemies.insert(oid, other.clone());
                    for solid in [false, true] {
                        if solid {
                            world.tiles.insert(
                                pos,
                                DynamicTile {
                                    position: pos,
                                    block: 216,
                                    team: 1,
                                    ..Default::default()
                                },
                            );
                        } else {
                            world.tiles.remove(&pos);
                        }
                        for initial in [0., 0.001, 0.08, 0.09, 0.5, 0.99, 1.] {
                            for dt in [0.5, 1., 2.] {
                                world.enemies.get_mut(&id).unwrap().elevation = initial;
                                crate::network::simulation::simulate_unit_elevation(&world, dt);
                                let el = world.enemies.get(&id).unwrap().elevation;
                                rises += i32::from(el > initial);
                                count += 1;
                                data.write_s(kind).unwrap();
                                data.write_s(blocker).unwrap();
                                data.write_bool(solid).unwrap();
                                for v in [other.x, other.y, h, initial, dt, el] {
                                    data.write_f(v).unwrap();
                                }
                            }
                        }
                    }
                }
            }
            world.enemies.remove(&oid);
        }
    }
    assert_eq!(count, 20160);
    assert_eq!(rises, 9504);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("landing.bin"), data).unwrap();
    }
}

#[test]
fn heavy_walkers_hit_grounded_enemies_and_break_scenery_on_foot_contact() {
    use crate::network::{combat::simulate_drowning, outbound::NOOP};
    let mut data = Vec::new();
    let mut contacts = 0;
    let mut broken = 0;
    let mut unloading = (0, 0);
    for kind in [13, 14, 47, 48] {
        for scenario in 0..if kind == 47 { 4 } else { 3 } {
            let unloaded = scenario == if kind == 47 { 3 } else { 2 };
            let disarmed = scenario == 1;
            let charged = !unloaded && scenario == 2;
            let mut world = authority_world();
            world.width = 64;
            world.height = 64;
            world.floors = vec![33; 64 * 64];
            world.overlays = vec![0; 64 * 64];
            world.base_blocks = vec![107; 64 * 64];
            world.base_centers = vec![false; 64 * 64];
            let pos = (30 << 16) | 30;
            world.tiles.insert(
                pos,
                DynamicTile {
                    position: pos,
                    block: 216,
                    team: 2,
                    occupied: vec![pos],
                    health: 320.,
                    ..Default::default()
                },
            );
            world.tile_footprint.insert(pos, pos);
            let source = spawn_unit_world(&world, kind, 1, 184., 184., 0.).unwrap();
            // CheckFootfalls seeds the generator at add(), after construction.
            world
                .game_state
                .extras
                .destruction
                .lock()
                .rand
                .set_seed(i64::from(source));
            let walker = world.enemies.get(&source).unwrap().clone();
            initial_legs(&world, &walker, unloaded);
            if disarmed {
                world
                    .enemies
                    .get_mut(&source)
                    .unwrap()
                    .apply_status(20, 1000.);
            }
            data.write_s(kind).unwrap();
            data.write_i(source).unwrap();
            data.write_bool(disarmed).unwrap();
            data.write_bool(charged).unwrap();
            data.write_bool(unloaded).unwrap();
            if kind == 47 && !charged {
                world.enemies.get_mut(&source).unwrap().ability_data = vec![-10_000.];
            }
            let mut ids = Vec::new();
            for (kind, team, x, y) in [
                (0, 2, 206., 196.),
                (1, 2, 244., 269.),
                (15, 2, 207., 196.),
                (0, 1, 206., 196.),
                (0, 2, 237., 241.),
                (0, 2, 280., 280.),
            ] {
                let id = spawn_unit_world(&world, kind, team, x, y, 0.).unwrap();
                let mut u = world.enemies.get_mut(&id).unwrap();
                u.health = 10000.;
                if ids.len() == 4 {
                    u.shield = 100.;
                }
                ids.push(id);
            }
            let mut previous = vec![10000.; ids.len()];
            for tick in 0..600 {
                crate::network::combat::advance_destruction(&world, &NOOP, 1.);

                let (dx, dy) = match tick / 150 {
                    0 => (0.75, 0.),
                    1 => (0., 0.75),
                    2 => (-0.75, 0.),
                    _ => (0., -0.75),
                };
                for id in &ids {
                    let mut other = world.enemies.get_mut(id).unwrap();
                    (other.velocity_x, other.velocity_y) = (0., 0.);
                }
                collision::sample_motion(&world, 1.);
                let mut u = world.enemies.get(&source).unwrap().clone();
                u.velocity_x = dx;
                u.velocity_y = dy;
                let drag = terrain_drag(&world, &u);
                integrate_world_velocity(&world, &NOOP, &mut u, 1., drag);
                unit_orders::waypoint::commit(&world, &u);
                terrain::resolve_footfalls(&world, &NOOP, source, 1, unit_stats(kind).unwrap());
                if kind == 47 {
                    crate::network::combat::enemy::apply_enemy_support_abilities(&world, &NOOP, 1.);
                }
                simulate_drowning(&world, &NOOP, 1.);
                data.write_f(u.x).unwrap();
                data.write_f(u.y).unwrap();
                let c = world
                    .game_state
                    .extras
                    .ground_contacts
                    .get(&source)
                    .unwrap();
                data.write_f(c.distance).unwrap();
                data.write_f(c.base_angle).unwrap();
                for &(x, y) in &c.feet {
                    data.write_f(x).unwrap();
                    data.write_f(y).unwrap();
                }
                drop(c);
                for (i, id) in ids.iter().enumerate() {
                    let target = world.enemies.get(id).unwrap();
                    if target.health != previous[i] {
                        assert!(!disarmed && target.team != 1 && target.elevation == 0.);
                        previous[i] = target.health;
                        if unloaded {
                            unloading.0 += 1;
                        } else {
                            contacts += 1;
                        }
                    }
                    for value in [
                        target.x,
                        target.y,
                        target.health,
                        target.shield,
                        target.velocity_x,
                        target.velocity_y,
                    ] {
                        data.write_f(value).unwrap();
                    }
                }
                let mut tombstones: Vec<_> = world
                    .tiles
                    .iter()
                    .filter(|t| t.block == 0)
                    .map(|t| t.position)
                    .collect();
                tombstones.sort_unstable();
                data.write_i(tombstones.len() as i32).unwrap();
                for pos in &tombstones {
                    data.write_i(*pos).unwrap();
                }
                data.write_f(world.tiles.get(&pos).map_or(0., |t| t.health))
                    .unwrap();
                if disarmed {
                    assert!(tombstones.is_empty());
                }
                if tick == 599 {
                    if unloaded {
                        unloading.1 += tombstones.len();
                    } else {
                        broken += tombstones.len();
                    }
                }
            }
        }
    }
    assert_eq!((contacts, broken), (138, 398));
    assert_eq!(unloading, (120, 321));
    save("footfalls.bin", data);
}

#[test]
fn impossible_tiles_kill_grounded_units_or_force_a_boost() {
    use crate::network::{outbound::NOOP, simulation::simulate_waves_and_enemies};
    let mut data = Vec::new();
    let mut totals = [0; 3];
    for team in [1, 2] {
        for kind in [
            0, 5, 6, 7, 9, 15, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 38, 45, 49, 56, 57,
        ] {
            if team == 2 && !matches!(kind, 0 | 5 | 6 | 7 | 30) {
                continue;
            }
            for (floor, block) in [(33, 0), (22, 0), (33, 218), (32, 0), (22, 218)] {
                if team == 2 && block == 0 {
                    continue;
                }
                let mut w = authority_world();
                w.wave_rules.write().waves_enabled = true;
                w.floors.fill(floor);
                *w.game_state.wave_time.write() = 9999.;
                if block != 0 {
                    super::wave_tests::place(&w, (16 << 16) | 16, block, 1);
                }
                let id = spawn_unit_world(&w, kind, team, 128., 128., 0.).unwrap();
                if team == 1 {
                    w.enemies.get_mut(&id).unwrap().authority =
                        UnitAuthority::Player { player_id: 7 };
                }
                data.write_b(team).unwrap();
                assert!(simulate_waves_and_enemies(&w, &NOOP, 1.).0);
                let height = w.enemies.get(&id).map_or(-1., |u| u.elevation);
                data.write_s(kind).unwrap();
                data.write_s(floor).unwrap();
                data.write_s(block).unwrap();
                data.write_f(height).unwrap();
                totals[if height < 0. {
                    0
                } else if height > 0. {
                    1
                } else {
                    2
                }] += 1;
            }
        }
    }
    save("unit-terrain.bin", data);
    assert_eq!(totals, [57, 20, 38]);
}

mod bounds;
mod redirect;
mod sites;
