use super::*;
use crate::network::{
    buildings::{area, construction},
    outbound::NOOP,
    units::unit_orders::flow,
};

// The map rectangle limits the destination for all commands. The portals
// used to approach it can differ for AI and player teams.
#[test]
fn bounded_orders_compare_ai_pvp_edges_and_reentry() {
    let mut data = vec![];
    let (mut moves, mut rejected) = (0, 0);
    for (team, waves, pvp) in [
        (1, true, false),
        (2, true, false),
        (2, true, true),
        (5, false, false),
    ] {
        for kind in [0, 25, 45] {
            for (from, to, wall) in [
                ((6, 8), (29, 18), false),
                ((4, 8), (6, 8), false),
                ((3, 8), (6, 8), false),
                ((5, 8), (29, 18), false),
                ((6, 8), (30, 13), false),
                ((6, 8), (29, 19), false),
                ((31, 12), (8, 12), false),
                ((12, 19), (12, 16), false),
                ((7, 12), (28, 12), true),
                ((6, 6), (17, 6), true),
                ((12, 8), (12, 16), true),
                ((9, 9), (14, 10), true),
            ] {
                let mut w = authority_world();
                let naval = unit_stats(kind).unwrap().water_move;
                w.floors.fill(if naval { 21 } else { 33 });
                let mut u = unit(kind);
                u.team = team;
                u.x = (8 * from.0) as f32;
                u.y = (8 * from.1) as f32;
                let goal = ((8 * to.0) as f32, (8 * to.1) as f32);
                {
                    let mut r = w.wave_rules.write();
                    r.default_team = 1;
                    r.waves_enabled = waves;
                    r.pvp = pvp;
                    r.attack_mode = false;
                }
                if wall {
                    for y in 6..=18 {
                        let pos = (12 << 16) | y;
                        w.tiles.insert(
                            pos,
                            DynamicTile {
                                block: 216,
                                position: pos,
                                team,
                                enabled: true,
                                ..Default::default()
                            },
                        );
                    }
                }
                construction::index_world(&mut w);
                area::set(&w, &NOOP, [6, 6, 23, 12]);
                data.write_b(team).unwrap();
                data.write_bool(waves).unwrap();
                data.write_bool(pvp).unwrap();
                data.write_s(kind).unwrap();
                data.write_bool(wall).unwrap();
                for f in [u.x, u.y, goal.0, goal.1] {
                    data.write_f(f).unwrap();
                }
                for tick in 1..=5 {
                    w.game_state.world_ticks.store(tick, Ordering::Relaxed);
                    let path = flow::request(&w, &u, goal, goal);
                    moves += i32::from(path.should_move);
                    rejected += i32::from(path.unreachable);
                    data.write_bool(path.should_move).unwrap();
                    data.write_bool(path.unreachable).unwrap();
                    data.write_f(path.dest_x).unwrap();
                    data.write_f(path.dest_y).unwrap();
                    data.write_i(path.next.map_or(-1, |(x, y)| (x << 16) | y))
                        .unwrap();
                }
            }
        }
    }
    assert_eq!((moves, rejected), (388, 264));
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("bounds.bin"), data).unwrap();
    }
}
