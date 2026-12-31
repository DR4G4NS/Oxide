//! Compare the automatic prebuild path with unmodified game ticks, including
//! whole inventories, motion, the mining beam and the actual construction site.
use super::{core_builder_tests::scenario, *};
use crate::{
    engine::typeio::TeamBlockPlan,
    network::{
        buildings::construction::{add_team_plan, is_construct_block},
        codec::Writes,
        outbound::NOOP,
        simulation::{simulate_waves_and_enemies, units::builder::prebuild::sort_plans},
    },
};

fn add(world: &DynamicWorld, x: i16, y: i16, block: i16) {
    add_team_plan(
        world,
        2,
        TeamBlockPlan {
            x,
            y,
            block,
            rotation: 0,
            config: vec![0],
        },
    );
}

fn queue(world: &DynamicWorld) -> Vec<i32> {
    world
        .team_build_plans
        .read()
        .teams
        .iter()
        .find(|g| g.team == 2)
        .map(|g| {
            g.plans
                .iter()
                .map(|p| (i32::from(p.x) << 16) | i32::from(p.y))
                .collect()
        })
        .unwrap_or_default()
}

fn frame(world: &DynamicWorld, id: i32, at: i32, item: i16, buffer: &mut Vec<u8>) -> (i16, i32) {
    let u = world.enemies.get(&id).unwrap().clone();
    let tile = world.tiles.get(&at).map(|v| v.clone()).unwrap_or_default();
    let pos = u.build_plans.first().map_or(-1, |p| p.position);
    let ore = mining::active_mine_tile(world, &u, None);
    let stored = world.game_state.team_items.get(&2).unwrap()[item as usize];
    let held = u
        .items
        .iter()
        .find(|&&(i, _)| i == item)
        .map_or(0, |&(_, n)| n);
    for v in [
        u.x,
        u.y,
        u.velocity_x,
        u.velocity_y,
        u.rotation,
        u.elevation,
        pos as f32,
        f32::from(tile.block),
        if is_construct_block(tile.block) {
            tile.production_progress
        } else {
            0.
        },
        stored as f32,
        held as f32,
        ore.unwrap_or(-1) as f32,
        u.mine_progress,
        if u.update_building { 1. } else { 0. },
        queue(world).len() as f32,
    ] {
        assert!(v.is_finite());
        buffer.write_f(v).unwrap();
    }
    (tile.block, stored)
}

#[test]
fn prebuild_sorts_priorities_collects_wall_and_floor_ore_and_resumes_work() {
    let mut trace = Vec::new();
    let mut totals = [0; 10];
    let mut stored = [0; 10];
    let mut ticks = 0;
    for kind in [35, 36, 37, 58, 59, 60] {
        let wall = kind >= 58;
        let item = if wall { 16 } else { 0 };
        let block = if wall { 236 } else { 217 };
        for mode in 0..10 {
            let mut world = scenario(false);
            {
                let mut rules = world.wave_rules.write();
                rules.planet = if mode == 0 {
                    "sun"
                } else if wall != (mode == 9) {
                    "erekir"
                } else {
                    "serpulo"
                }
                .into();
                rules.waves_enabled = mode == 7;
                rules.wave_timer = false;
                rules.infinite_resources = mode == 6;
                rules.team_rules.entry(2).or_default().prebuild_ai = true;
            }
            *world.game_state.wave_time.write() = 10000.;
            let n = match mode {
                2..=4 | 6 | 8 => 0,
                5 => 5,
                _ => 500,
            };
            world.game_state.team_items.get_mut(&2).unwrap()[item as usize] = n;
            let (ox, oy) = if mode == 2 { (36, 26) } else { (87, 65) };
            if matches!(mode, 2 | 3 | 5) {
                world.overlays[oy * 144 + ox] = if wall { 177 } else { 167 };
                if wall {
                    world.base_blocks[oy * 144 + ox] = 80;
                }
            }
            add(&world, 72, 59, block);
            if mode == 0 {
                world.overlays[65 * 144 + 87] = 167;
                for (x, y, b) in [
                    (22, 21, 257),
                    (17, 19, 261),
                    (23, 25, 181),
                    (87, 65, 325),
                    (23, 21, 257),
                    (19, 22, 287),
                ] {
                    add(&world, x, y, b);
                }
            }
            sort_plans(&world);
            let initial = queue(&world);
            trace.write_i(initial.len() as i32).unwrap();
            for p in initial {
                trace.write_i(p).unwrap();
            }
            let id = spawn_unit_world(&world, kind, 2, 480., 445., 137.).unwrap();
            trace.write_i(id).unwrap();
            let steps = match mode {
                0 | 2 | 3 | 5 => 1800,
                4 | 9 => 245,
                _ => 720,
            };
            trace.write_i(steps).unwrap();
            for t in 1..=steps {
                let dt = if mode == 2 {
                    [0.5, 1.25, 1.75, 1., 1.][t as usize % 5]
                } else {
                    1.
                };
                *world.game_state.simulation_time.write() += dt;
                trace.write_f(dt).unwrap();
                if t == 181 && mode == 8 {
                    world.game_state.team_items.get_mut(&2).unwrap()[item as usize] = 500;
                }
                mining::advance_mining_transfers(&world, dt);
                collision::sample_motion(&world, dt);
                simulate_waves_and_enemies(&world, &NOOP, dt);
                if t % 83 == 1 {
                    crate::network::combat::checkpoint::replay::interrupt(&world);
                }
                let (b, s) = frame(&world, id, (72 << 16) | 59, item, &mut trace);
                ticks += 1;
                if t == steps {
                    if b == block {
                        totals[mode] += 1;
                    }
                    stored[mode] += s;
                }
            }
        }
    }
    if let Ok(dir) = std::env::var("OXIDE_BUILDER_FIXTURES") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/prebuild.bin"), trace).unwrap();
    }
    assert_eq!(ticks, 63420);
    assert_eq!(totals, [6, 6, 6, 6, 0, 6, 6, 6, 6, 0]);
    assert_eq!(stored, [2580, 2856, 266, 266, 0, 296, 0, 2856, 2856, 3000]);
}
