//! Core ships run their own builder independently of the team plan producer.
use super::{
    builder_tests::{builder_world, destroyed},
    wave_tests::place,
    *,
};
use crate::network::{outbound::NOOP, simulation::simulate_waves_and_enemies};

pub(super) fn scenario(fast: bool) -> DynamicWorld {
    let world = builder_world();
    {
        let mut rules = world.wave_rules.write();
        rules.waves_enabled = false;
        rules.attack_mode = true;
        rules.can_game_over = false;
        rules.enemy_core_build_radius = 0.;
        rules.team_rules.entry(2).or_default().build_ai = fast;
    }
    place(&world, (20 << 16) | 20, 339, 2);
    world.game_state.team_items.insert(2, vec![500; 22]);
    world
}

fn step(world: &DynamicWorld, count: usize) {
    for _ in 0..count {
        *world.game_state.simulation_time.write() += 1.;
        collision::sample_motion(world, 1.);
        simulate_waves_and_enemies(world, &NOOP, 1.);
    }
}

#[test]
fn team_build_ai_approaches_then_constructs_own_team_tombstone() {
    let world = scenario(true);
    let at = destroyed(&world, 2, 112, 59);
    let id = spawn_unit_world(&world, 35, 2, 480., 445., 137.).unwrap();
    step(&world, 15);
    assert!(world.enemies.get(&id).unwrap().velocity_x > 0.);
    assert_eq!(world.tiles.get(&at).unwrap().production_progress, 0.);
    step(&world, 700);
    let wall = world.tiles.get(&at).unwrap().clone();
    assert_eq!((wall.block, wall.team), (217, 2));
    assert_eq!(world.game_state.team_items.get(&2).unwrap()[0], 476);
}

#[test]
fn team_build_ai_gives_each_builder_an_independent_plan_in_one_tick() {
    let world = scenario(true);
    let mut expected = Vec::new();
    let mut ships = Vec::new();
    for n in 0..8 {
        expected.push(destroyed(&world, 2, 50 + n * 3, 68));
        ships.push(spawn_unit_world(&world, 35, 2, 480., 445., 137.).unwrap());
    }
    step(&world, 10);
    let mut plans = Vec::new();
    for id in ships {
        let ship = world.enemies.get(&id).unwrap().clone();
        assert_eq!(ship.build_plans.len(), 1);
        plans.push(ship.build_plans[0].position);
    }
    plans.sort();
    assert_eq!(plans, expected);
    step(&world, 1);
    for pos in plans {
        assert!(world.tiles.get(&pos).unwrap().production_progress > 0.);
    }
}

#[test]
fn team_build_ai_retries_starved_work_after_a_long_pause() {
    let world = scenario(true);
    world.game_state.team_items.insert(2, vec![0; 22]);
    let at = destroyed(&world, 2, 63, 59);
    let id = spawn_unit_world(&world, 35, 2, 480., 445., 137.).unwrap();
    step(&world, 420);
    assert_eq!(world.enemies.get(&id).unwrap().build_plans[0].position, at);
    assert_eq!(world.tiles.get(&at).unwrap().production_progress, 0.);
    world.game_state.team_items.insert(2, vec![500; 22]);
    step(&world, 400);
    assert_eq!(world.tiles.get(&at).unwrap().block, 217);
}

#[test]
fn team_build_ai_scans_at_ten_or_one_hundred_twenty_ticks() {
    for (fast, period) in [(true, 10), (false, 120)] {
        let world = scenario(fast);
        let at = destroyed(&world, 2, 63, 59);
        let id = spawn_unit_world(&world, 35, 2, 480., 445., 137.).unwrap();
        step(&world, period - 1);
        assert!(world.enemies.get(&id).unwrap().build_plans.is_empty());
        step(&world, 1);
        assert_eq!(world.enemies.get(&id).unwrap().build_plans[0].position, at);
        assert_eq!(world.tiles.get(&at).unwrap().production_progress, 0.);
        step(&world, 1);
        assert!(world.tiles.get(&at).unwrap().production_progress > 0.);
    }
}

#[test]
fn team_build_ai_ignores_other_team_tombstones() {
    let world = scenario(true);
    let at = destroyed(&world, 1, 63, 59);
    let id = spawn_unit_world(&world, 35, 2, 480., 445., 137.).unwrap();
    step(&world, 150);
    assert!(world.enemies.get(&id).unwrap().build_plans.is_empty());
    let wall = world.tiles.get(&at).unwrap().clone();
    assert_eq!(
        (wall.team, wall.block, wall.production_progress),
        (1, 0, 0.)
    );
}

#[test]
fn team_build_ai_skips_sites_covered_by_enemy_turrets_and_rotates_the_queue() {
    let world = scenario(true);
    let safe = destroyed(&world, 2, 44, 62);
    let dangerous = destroyed(&world, 2, 115, 62);
    place(&world, (90 << 16) | 62, 349, 1);
    let id = spawn_unit_world(&world, 35, 2, 480., 445., 137.).unwrap();
    step(&world, 10);
    assert!(world.enemies.get(&id).unwrap().build_plans.is_empty());
    step(&world, 10);
    assert_eq!(
        world.enemies.get(&id).unwrap().build_plans[0].position,
        safe
    );
    assert_eq!(world.tiles.get(&dangerous).unwrap().production_progress, 0.);
}

/// Compare the full controller update for all six ships. Keep the enemy
/// stationary and isolate chassis and builder decisions from bullet recoil.
#[test]
fn core_builder_retreat_queue_delivery_and_payments() {
    use crate::network::codec::Writes;
    let mut trace = Vec::new();
    let mut totals = [0; 9];
    for kind in [35, 36, 37, 58, 59, 60] {
        for mode in 0..9 {
            let world = scenario(mode != 1);
            if mode == 5 {
                let mut rules = world.wave_rules.write();
                rules.waves_enabled = true;
                rules.wave_timer = false;
                rules.team_rules.entry(2).or_default().rts_ai = true;
                *world.game_state.wave_time.write() = 10000.;
            }
            if mode == 2 {
                world.game_state.team_items.get_mut(&2).unwrap()[0] = 5;
            }
            if mode == 8 {
                world.wave_rules.write().infinite_resources = true;
            }
            let seed = 92100 + i64::from(kind) * 10 + mode;
            world
                .game_state
                .extras
                .destruction
                .lock()
                .rand
                .set_seed(seed);
            let id = spawn_unit_world(&world, kind, 2, 480., 445., 137.).unwrap();
            trace.write_i(id).unwrap();
            if let Some(mut w) = world.game_state.extras.weapons.get_mut(&id) {
                for m in &mut w.mounts {
                    m.reload = 1000000.;
                }
            }
            let target = if matches!(mode, 0 | 4 | 7) { 112 } else { 72 };
            let at = if matches!(mode, 3 | 6) {
                (72 << 16) | 59
            } else {
                destroyed(&world, 2, target, 59)
            };
            if mode == 4 {
                place(&world, (90 << 16) | 62, 349, 1);
            }
            let mut threat = None;
            for t in 1..=720 {
                if mode == 2 && t == 193 {
                    world.game_state.team_items.get_mut(&2).unwrap()[0] = 500;
                }
                if (t == 1 && matches!(mode, 3 | 6)) || (t == 41 && mode == 7) {
                    let x = if mode == 6 { 540. } else { 770. };
                    threat = spawn_unit_world(&world, 0, 1, x, 445., 0.);
                }
                if t == 191 && mode == 7 {
                    world.enemies.remove(&threat.unwrap());
                }
                step(&world, 1);
                if t % 83 == 1 {
                    crate::network::combat::checkpoint::replay::interrupt(&world);
                }
                let u = world.enemies.get(&id).unwrap().clone();
                let (block, _) = super::builder_tests::sample(&world, &u, at, &mut trace);
                if t == 720 && block == 217 {
                    totals[mode as usize] += 1;
                }
            }
        }
    }
    if let Ok(dir) = std::env::var("OXIDE_BUILDER_FIXTURES") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/core-orders.bin"), trace).unwrap();
    }
    assert_eq!(totals, [6, 6, 6, 0, 0, 6, 0, 6, 6]);
}

#[test]
fn player_deletion_cancels_the_plan_a_core_ship_is_approaching() {
    let world = scenario(true);
    let at = destroyed(&world, 2, 112, 59);
    let id = spawn_unit_world(&world, 35, 2, 480., 445., 137.).unwrap();
    step(&world, 11);
    assert_eq!(world.enemies.get(&id).unwrap().build_plans[0].position, at);
    crate::network::buildings::construction::remove_team_plan(&world, 2, 112, 59);
    step(&world, 1);
    assert!(world.enemies.get(&id).unwrap().build_plans.is_empty());
    step(&world, 300);
    let site = world.tiles.get(&at).unwrap().clone();
    assert_eq!((site.block, site.stored_amount), (0, 0));
    assert_eq!(world.game_state.team_items.get(&2).unwrap()[0], 500);
}

#[test]
fn building_and_payload_footprints_clear_only_intersecting_team_plans() {
    use crate::{
        engine::typeio::{TeamBlockPlan, TeamPlans},
        network::{buildings::plans, codec::Writes},
    };
    let world = scenario(true);
    let mut trace = Vec::new();
    let mut removed = 0;
    // One example of each vanilla footprint, including odd/even anchors.
    let blocks = [216, 217, 182, 233, 323, 344, 382, 383];
    for build in blocks {
        for planned in blocks {
            let mut grid = Vec::new();
            for x in 11..=29 {
                for y in 11..=29 {
                    grid.push(TeamBlockPlan {
                        x,
                        y,
                        block: planned,
                        rotation: 0,
                        config: vec![0],
                    });
                }
            }
            world.team_build_plans.write().teams = vec![
                TeamPlans {
                    team: 1,
                    plans: grid.clone(),
                },
                TeamPlans {
                    team: 2,
                    plans: grid.clone(),
                },
            ];
            plans::placed(&world, 2, (20 << 16) | 20, build);
            let plans = world.team_build_plans.read();
            assert_eq!(plans.teams[0].plans, grid);
            let own = &plans.teams[1].plans;
            let dim = |id| usize::from(crate::game::content::block_size(id));
            let expected = (dim(build) + dim(planned) - 1).pow(2);
            assert_eq!(grid.len() - own.len(), expected);
            removed += expected;
            trace.write_s(build).unwrap();
            trace.write_s(planned).unwrap();
            trace.write_i(own.len() as i32).unwrap();
            for p in own {
                trace.write_s(p.x).unwrap();
                trace.write_s(p.y).unwrap();
            }
        }
    }
    assert_eq!(removed, 5154);
    if let Ok(dir) = std::env::var("OXIDE_BUILDER_FIXTURES") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/plan-overlap.bin"), trace).unwrap();
    }
}
