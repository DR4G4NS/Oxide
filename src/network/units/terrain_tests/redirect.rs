use super::*;
use crate::compat_target::SimulationVersion;
use crate::network::units::unit_orders::flow;

#[test]
fn repeated_retargets_around_a_barrier_follow_the_profile_path_cache() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = vec![];
        let mut routes = 0;
        let mut samples = 0;
        for kind in [0, 1, 4, 5, 10, 12, 28, 30, 33, 45, 56, 57] {
            let stats = unit_stats(kind).unwrap();
            for scenario in 0..4 {
                let mut world = authority_world();
                world.game_state.simulation_version = version;
                let mut u = unit(kind);
                let floor = if stats.water_move { 22 } else { 33 };
                world.floors.fill(floor);
                let span = if scenario % 2 == 0 { 8..=30 } else { 10..=28 };
                data.write_s(kind).unwrap();
                data.write_s(floor).unwrap();
                data.write_i(scenario).unwrap();
                data.write_i(span.clone().count() as i32).unwrap();
                for y in span {
                    let pos = (19 << 16) | y;
                    data.write_i(pos).unwrap();
                    world.tiles.insert(
                        pos,
                        DynamicTile {
                            block: 216,
                            team: 1,
                            enabled: true,
                            position: pos,
                            ..Default::default()
                        },
                    );
                }
                crate::network::buildings::construction::index_world(&mut world);
                let mut count = 0;
                for tick in 1..=134 {
                    world.game_state.world_ticks.store(tick, Ordering::Relaxed);
                    *world.game_state.simulation_time.write() = 1000. + tick as f32;
                    // Keep the body on a tile until a new route is ready, then
                    // advance across a tile boundary to force a fresh lookup.
                    u.x = if (tick / 6) % 2 == 0 { 64. } else { 72. };
                    u.y = if scenario < 2 { 152. } else { 160. };
                    let y = match tick {
                        1..=7 => 8,
                        8..=16 => 31,
                        17..=21 => 8,
                        22..=25 => 31,
                        26..=29 => 8,
                        30 => 31,
                        31 => 8,
                        32..=39 => 31,
                        40..=55 => 28,
                        56..=67 => 31,
                        68..=100 => 28,
                        101..=105 => 31,
                        106..=117 => 8,
                        118..=122 => 31,
                        _ => 8,
                    };
                    let ny = if scenario % 2 == 0 { y } else { 39 - y };
                    let shared = (248., ny as f32 * 8.);
                    let target = if (106..=117).contains(&tick) {
                        (88., 176.)
                    } else if scenario >= 2 {
                        (232., shared.1 + 8.)
                    } else {
                        shared
                    };
                    for value in [u.x, u.y, target.0, target.1, shared.0, shared.1] {
                        data.write_f(value).unwrap();
                    }
                    let result = flow::request(&world, &u, target, shared);
                    if matches!(tick, 1 | 8 | 29 | 33 | 56 | 79 | 126) {
                        world.enemies.insert(u.id, u.clone());
                        crate::network::combat::checkpoint::replay::interrupt(&world);
                    }
                    data.write_bool(result.should_move).unwrap();
                    data.write_bool(result.unreachable).unwrap();
                    data.write_f(result.dest_x).unwrap();
                    data.write_f(result.dest_y).unwrap();
                    data.write_i(result.next.map_or(-1, |(x, y)| (x << 16) | y))
                        .unwrap();
                    count += usize::from(result.should_move);
                    samples += 1;
                }
                assert!(count >= 50, "no path {kind}/{scenario}");
                routes += 1;
            }
        }
        assert_eq!((routes, samples), (48, 6432));
        if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("redirect-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}

#[test]
fn fresh_order_after_each_door_change_uses_the_updated_channel_and_shoreline() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        for kind in [0, 4, 25, 30, 33, 45] {
            for goal in [80., 104.] {
                for block in [228, 229] {
                    for open in [false, true] {
                        door_trace(&mut data, version, kind, goal, block, open);
                    }
                }
            }
        }
        if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("channel-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}

fn door_trace(
    data: &mut Vec<u8>,
    version: SimulationVersion,
    kind: i16,
    goal_y: f32,
    block: i16,
    initially_open: bool,
) {
    use crate::network::{outbound::NOOP, wire::tile_config::control_door};
    let channel = unit_stats(kind).unwrap().water_move;
    let mut world = authority_world();
    world.game_state.simulation_version = version;
    world.floors.fill(33);
    if channel {
        world.floors[404..421].fill(21);
    }
    let pos = (12 << 16) | 10;
    world.tiles.insert(
        pos,
        DynamicTile {
            position: pos,
            occupied: crate::network::buildings::construction::block_footprint(&world, pos, block)
                .unwrap(),
            block,
            team: 1,
            door_open: initially_open,
            enabled: true,
            ..Default::default()
        },
    );
    crate::network::buildings::construction::index_world(&mut world);
    let mut u = unit(kind);
    u.x = 48.;
    u.y = 80.;
    let goal = (120., goal_y);
    data.write_s(kind).unwrap();
    data.write_f(goal_y).unwrap();
    data.write_s(block).unwrap();
    data.write_bool(initially_open).unwrap();
    for stage in 0..3 {
        *world.game_state.simulation_time.write() = 1000. + stage as f32 * 100.;
        let open = initially_open ^ (stage == 1);
        if stage != 0 {
            let tile = world.tiles.get(&pos).unwrap().clone();
            assert!(control_door(&world, &NOOP, &tile, open));
        }
        data.write_bool(world.tiles.get(&pos).unwrap().door_open)
            .unwrap();
        for tick in 1..=8 {
            world
                .game_state
                .world_ticks
                .store(40 * stage + tick, Ordering::Relaxed);
            let path = flow::request(&world, &u, goal, goal);
            if kind == 0 && goal_y == 80. && open && tick == 1 {
                // Opening an existing door leaves the cost of its
                // neighbours elevated. A fresh open door does not.
                assert_eq!(path.should_move, stage == 0);
            }
            data.write_bool(path.should_move).unwrap();
            data.write_bool(path.unreachable).unwrap();
            data.write_f(path.dest_x).unwrap();
            data.write_f(path.dest_y).unwrap();
            data.write_i(path.next.map_or(-1, |(x, y)| (x << 16) | y))
                .unwrap();
            if kind == 25 && open && tick == 2 {
                let can_cross = version == SimulationVersion::Current;
                assert_eq!(path.dest_x, if can_cross { 120. } else { 88. });
            }
        }
    }
}
