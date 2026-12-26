use super::{authority_tests::authority_world, wave_tests::place, *};
use crate::{
    engine::{
        base_parts::{BaseParts, Design},
        typeio::TeamBlockPlan,
    },
    network::{codec::Writes, outbound::NOOP, simulation::teams},
};
use std::{path::Path, sync::Arc};

const W: i32 = 144;
const H: i32 = 120;
const HOME: i32 = (66 << 16) | 63;
const FOE: i32 = (128 << 16) | 23;
const SPAWN: i32 = (9 << 16) | 28;

fn environment(catalog: Arc<BaseParts>, terrain: i32, mode: i32) -> DynamicWorld {
    let mut w = authority_world();
    w.game_state.base_parts = catalog;
    w.width = W;
    w.height = H;
    let count = (W * H) as usize;
    w.floors = vec![if terrain == 1 { 39 } else { 33 }; count];
    w.base_blocks = vec![0; count];
    w.base_centers = vec![false; count];
    w.overlays = vec![0; count];
    w.core_position = FOE;
    for y in 0..H {
        for x in 0..W {
            let i = (x + y * W) as usize;
            let overlay = match terrain {
                0 | 1 => 0,
                2..=7 => 165 + terrain,
                8 => {
                    if ((x + 9) / 13 + y / 15) % 3 == 1 {
                        170
                    } else {
                        0
                    }
                }
                9 => 167 + ((x / 16) + (y / 14)) % 6,
                10 => {
                    if (x + y) % 2 == 1 {
                        167
                    } else {
                        168
                    }
                }
                _ => {
                    if (x / 10 + y / 18) % 2 == 1 {
                        169
                    } else {
                        172
                    }
                }
            };
            w.overlays[i] = overlay as i16;
            if mode == 4 && (x < 42 || y < 35) {
                w.floors[i] = 21;
            }
            if mode == 5 && x > 14 && x < 39 && y % 19 > 3 {
                w.base_blocks[i] = 80;
            }
        }
    }
    {
        let mut r = w.wave_rules.write();
        r.attack_mode = true;
        r.waves_enabled = true;
        r.waves_spawn_at_cores = false;
        r.enemy_core_build_radius = if mode == 5 { 144. } else { 0. };
        r.border_darkness = mode != 2;
        r.team_rules.insert(
            2,
            TeamRule {
                build_ai: true,
                build_ai_tier: [0., 0.17, 0.5, 0.8, 1., 0.6][mode as usize],
                ai_core_spawn: false,
                ..Default::default()
            },
        );
    }
    place(&w, HOME, if mode % 2 == 0 { 339 } else { 340 }, 2);
    if mode == 1 || mode >= 3 {
        w.enemy_spawns.write().push((9, 28));
        place(&w, FOE, 339, 1);
    }
    w
}

#[test]
fn base_growth_queues_complete_designs_and_reserves_a_ground_route() {
    let external = std::env::var_os("OXIDE_BASE_FIXTURES");
    let full = external.is_some();
    let catalog = if full {
        let file = std::env::var_os("OXIDE_BASE_JAR").unwrap();
        BaseParts::load(Path::new(&file)).unwrap()
    } else {
        let mut catalog = BaseParts::default();
        let sample = Design {
            width: 1,
            height: 1,
            center: (0, 0),
            score: 1.,
            tiles: vec![TeamBlockPlan {
                x: 0,
                y: 0,
                block: 216,
                rotation: 0,
                config: vec![0],
            }],
        };
        catalog.groups.insert(None, vec![sample.clone()]);
        catalog.groups.insert(Some(0), vec![sample]);
        catalog
    };
    let catalog = Arc::new(catalog);
    let mut data = Vec::new();
    let mut issued = 0;
    let mut total = 0;
    let mut routes = 0;
    let mut cases = 0;
    for terrain in 0..if full { 12 } else { 3 } {
        for mode in 0..6 {
            let w = environment(catalog.clone(), terrain, mode);
            let seed = 237 + terrain * 37 + mode * 419;
            let ticks = if full { 360 } else { 100 };
            data.write_i(mode).unwrap();
            data.write_i(terrain).unwrap();
            data.write_i(seed).unwrap();
            data.write_i(ticks).unwrap();
            data.write_i(HOME).unwrap();
            data.write_i(FOE).unwrap();
            data.write_i(SPAWN).unwrap();
            for i in 0..(W * H) as usize {
                data.write_s(w.floors[i]).unwrap();
                data.write_s(w.overlays[i]).unwrap();
                data.write_s(w.base_blocks[i]).unwrap();
            }
            w.game_state
                .extras
                .destruction
                .lock()
                .rand
                .set_seed(i64::from(seed));
            let mut current = 0;
            let mut clear = 0;
            for tick in 1..=ticks {
                if tick == clear {
                    w.team_build_plans.write().teams.clear();
                    current = 0;
                }
                *w.game_state.simulation_time.write() = tick as f32;
                teams::update(&w, &NOOP);
                let path = {
                    let bases = w.strategy.bases.lock();
                    let state = &bases[&2];
                    data.write_bool(state.scanning).unwrap();
                    data.write_i(state.corridor.len() as i32).unwrap();
                    if tick == ticks && !state.corridor.is_empty() {
                        routes += 1;
                    }
                    state.corridor.clone()
                };
                let groups = w.team_build_plans.read();
                let plans = groups.teams.first().map_or(&[][..], |g| g.plans.as_slice());
                let fresh = current == 0 && !plans.is_empty();
                current = plans.len();
                data.write_i(current as i32).unwrap();
                data.write_bool(fresh).unwrap();
                if fresh {
                    issued += 1;
                    clear = tick + 17;
                    for p in plans {
                        let key = (i32::from(p.x) << 16) | i32::from(p.y);
                        if crate::game::content::block_navigation(p.block).solid {
                            assert!(!path.contains(&key));
                        }
                        assert!(i32::from(p.x) < W && i32::from(p.y) < H);
                        data.write_s(p.x).unwrap();
                        data.write_s(p.y).unwrap();
                        data.write_s(p.block).unwrap();
                        data.write_s(p.rotation).unwrap();
                        data.write_i(p.config.len() as i32).unwrap();
                        data.extend(&p.config);
                        total += 1;
                    }
                }
                let (a, b) = w.game_state.extras.destruction.lock().rand.state();
                data.write_l(a as i64).unwrap();
                data.write_l(b as i64).unwrap();
            }
            cases += 1;
        }
    }
    eprintln!("base ai cases={cases} issued={issued} tiles={total} routes={routes}");
    assert!(issued > 10 && routes > 0);
    if let Some(dir) = external {
        std::fs::write(Path::new(&dir).join("base-growth.bin"), data).unwrap();
    }
}
