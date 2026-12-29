//! Compare the wakeup order following a RotateBlock call and a quick
//! rotation from a construction plan. Both preserve the original building.
use super::*;
use crate::network::{
    buildings::{activity, construction::replacement},
    codec::Writes,
    outbound::NOOP,
    wire::tile_config::apply_rotate_block,
};

const ORIGIN: i32 = (44 << 16) | 104;
const PEER: i32 = ORIGIN + (1 << 16);

#[test]
fn rotation_resets_the_idle_clock_and_wakes_only_friendly_neighbors() {
    let mut out = Vec::new();
    let admin = test_admin();
    let power = Default::default();
    for block in [257, 258, 260, 286, 287, 288, 296] {
        for plan in [false, true] {
            for team in [1, 2] {
                for at in [40u8, 78] {
                    let (mut w, _, _, _) = legacy_weapons_test_world();
                    w.base_blocks.fill(0);
                    w.floors.fill(33);
                    w.wave_rules.write().enemy_core_build_radius = 0.;
                    if block == 296 {
                        let mut rules = w.wave_rules.write();
                        rules.env = 17;
                        rules.apply_map_planet();
                    }
                    let w = Arc::new(w);
                    let mut pilot = player();
                    pilot.x = 44. * 8.;
                    pilot.y = 104. * 8.;
                    replacement::set_block(&w, ORIGIN, block, 1, 0).unwrap();
                    replacement::set_block(&w, PEER, block, team, 0).unwrap();
                    let generations = [ORIGIN, PEER].map(|p| w.tiles.get(&p).unwrap().generation);
                    out.write_s(block).unwrap();
                    out.write_b(plan as u8).unwrap();
                    out.write_b(team).unwrap();
                    out.write_b(at).unwrap();
                    for tick in 0..148 {
                        if tick == at {
                            if plan {
                                apply_build_plans(
                                    &mut pilot,
                                    &[BuildPlan {
                                        breaking: false,
                                        position: ORIGIN,
                                        block,
                                        rotation: 1,
                                        config: vec![0],
                                    }],
                                    &w,
                                    &NOOP,
                                    &admin,
                                    true,
                                )
                                .unwrap();
                            } else {
                                assert_eq!(
                                    apply_rotate_block(&pilot, &w, ORIGIN, true),
                                    Some(ORIGIN)
                                );
                            }
                            assert_eq!(w.tiles.get(&ORIGIN).unwrap().rotation, 1, "block={block}");
                        }
                        activity::simulate_active_buildings(&w, &NOOP, 1., &power);
                        for (index, pos) in [ORIGIN, PEER].into_iter().enumerate() {
                            let tile = w.tiles.get(&pos).unwrap().clone();
                            assert_eq!(tile.generation, generations[index]);
                            let slot = w
                                .game_state
                                .extras
                                .buildings
                                .lock()
                                .slot(pos, tile.generation);
                            let reset = index == 0 || team == 1;
                            let active = tick < 59 || reset && (at..at + 59).contains(&tick);
                            assert_eq!(slot.is_some(), active, "block={block} at={at} tick={tick}");
                            out.write_b(tile.rotation).unwrap();
                            out.write_i(slot.map_or(-1, |s| s as i32)).unwrap();
                        }
                    }
                }
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("rotation-turns.bin"), out).unwrap();
    }
}
