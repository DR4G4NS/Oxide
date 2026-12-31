use super::*;
use crate::network::{
    buildings::construction::building_world_center,
    combat::{advance_destruction, simulate_projectiles},
    simulation::simulate_waves_and_enemies,
};

/// Use the same pilot entering the EMP radius after launch for every core
/// footprint. The beam mounts have an independent fixture (CheckPlasma).
#[test]
fn naval_emp_crosses_the_shoreline_and_damages_core_and_late_arrival() {
    let mut data = Vec::new();
    for block in 339..=344 {
        for seed in [1111, 2312, 303, 485] {
            let mut world = authority_world();
            world.width = 128;
            world.height = 128;
            world.floors = vec![22; 128 * 128];
            world.base_blocks = vec![0; 128 * 128];
            world.base_centers = vec![false; 128 * 128];
            world.overlays = vec![0; 128 * 128];
            world.core_position = (40 << 16) | 100;
            world.core_max_health = crate::game::content::block_health(block);
            *world.game_state.core_health.write() = world.core_max_health;
            let (base, team) = match seed {
                1111 => (1., 1.),
                2312 => (1., 2.),
                303 => (1.5, 0.5),
                _ => (1.25, 2.),
            };
            {
                let mut rules = world.wave_rules.write();
                rules.waves_enabled = true;
                rules.block_health_multiplier = base;
                rules
                    .team_rules
                    .entry(1)
                    .or_default()
                    .block_health_multiplier = team;
            }
            *world.game_state.wave_time.write() = 9999.;
            place(&world, world.core_position, block, 1);
            let (x, y) = building_world_center(world.core_position, block);
            let id = spawn_unit_world(&world, 34, 2, x + 80., y, 180.).unwrap();
            world
                .game_state
                .extras
                .destruction
                .lock()
                .rand
                .set_seed(i64::from(seed));
            data.write_s(block).unwrap();
            data.write_i(seed).unwrap();
            data.write_i(id).unwrap();
            data.write_f(base).unwrap();
            data.write_f(team).unwrap();
            let mut launch = 0;
            for t in 1..=12 {
                *world.game_state.simulation_time.write() = 240. + t as f32;
                mounts::advance_scheduled(&world, &NOOP, 1.);
                collision::sample_motion(&world, 1.);
                simulate_waves_and_enemies(&world, &NOOP, 1.);
                if world.projectiles.iter().any(|p| p.bullet_id == 60) {
                    launch = t;
                    break;
                }
            }
            assert!(launch > 0);
            data.write_b(launch).unwrap();
            let shot = world
                .projectiles
                .iter()
                .find(|p| p.bullet_id == 60)
                .unwrap()
                .clone();
            let m = shot.motion.unwrap();
            for f in [m.x, m.y, m.vx, m.vy, shot.aim_x, shot.aim_y] {
                data.write_f(f).unwrap();
            }
            world.enemies.remove(&id);
            world.unregister_unit_group(id);
            let pilot = spawn_unit_world(&world, 35, 1, x, y + 10., 0.).unwrap();
            world.enemies.get_mut(&pilot).unwrap().health = 350.;
            world.projectiles.retain(|_, p| p.bullet_id == 60);
            let mut tick = 0;
            while !world.projectiles.is_empty() {
                tick += 1;
                assert!(tick < 40);
                *world.game_state.simulation_time.write() += 1.;
                simulate_projectiles(&world, &NOOP, 1.);
            }
            advance_destruction(&world, &NOOP, 1.);
            let health = world.enemies.get(&pilot).unwrap().health;
            let core_health = *world.game_state.core_health.read();
            assert!(health < 350. && core_health < world.core_max_health);
            data.write_b(tick).unwrap();
            data.write_f(health).unwrap();
            data.write_f(core_health).unwrap();
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_WAVE_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("naval-emp.bin"), data).unwrap();
    }
}
