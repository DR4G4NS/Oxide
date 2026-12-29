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
