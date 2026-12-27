use super::*;
use crate::compat_target::SimulationVersion;
use crate::game::bullet_catalog::{bullet_collision, bullet_stats};
use crate::network::outbound::NOOP;

fn save(name: &str, bytes: Vec<u8>) {
    if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join(name), bytes).unwrap();
    }
}

fn sample(data: &mut Vec<u8>, shot: &Projectile) {
    let m = shot.motion.expect("moving round");
    assert_eq!(projectile_position(shot), (m.x, m.y));
    for value in [m.x, m.y, m.vx, m.vy, m.age, shot.total_ticks] {
        assert!(value.is_finite());
        data.write_f(value).unwrap();
    }
}

#[test]
fn moving_projectile_launch_drag_weave_and_lifetime_follow_the_owner() {
    let (world, _) = tests::test_world();
    let mut bytes = Vec::new();
    let mut id = 4_000_000;
    let mut types = 0;
    for kind in 0..202 {
        let stats = bullet_stats(kind).unwrap();
        if !bullet_collision(kind).collides
            || stats.speed <= 0.001
            || stats.instant_disappear
            || kind == 194
        {
            continue;
        }
        types += 1;
        for (angle, vel, life, vx, vy) in [
            (0.0, 1.0, 1.0, 0.0, 0.0),
            (35.8, 1.0, 1.0, 1.2, 0.9),
            (-124.3, 0.85, 1.14, 1.0, 1.5),
            (128.29, 1.15, 0.93, 1.0, -0.31),
        ] {
            let mut p = tests::lightning_test_projectile(id, kind, 208.0);
            p.source_x = 120.0;
            p.source_y = 120.0;
            p.lifetime_scale = life;
            p.shooter_id = 11;
            world.weapon_aims.insert((false, 11), (180.0, 129.0));
            world
                .game_state
                .extras
                .destruction
                .lock()
                .rand
                .set_seed(1234);
            p.launch_motion(&world, id, angle, vel, (vx, vy));
            assert!(p.total_ticks <= life * stats.lifetime + 0.0001);
            let updates = (p.total_ticks.ceil() as i32 - 1).clamp(0, 30);
            bytes.write_s(kind).unwrap();
            bytes.write_i(id).unwrap();
            for arg in [angle, vel, life, vx, vy] {
                bytes.write_f(arg).unwrap();
            }
            bytes.write_i(updates).unwrap();
            sample(&mut bytes, &p);
            for tick in 1..=updates {
                p.advance_motion(&world, 1.0, None);
                if tick == 1 {
                    assert_eq!(projectile_position(&p), (120.0, 120.0));
                }
                sample(&mut bytes, &p);
            }
            id += 1;
        }
    }
    assert_eq!(types, 125);
    save("bullet-motion.bin", bytes);
}

#[test]
fn guiding_and_healing_projectiles_choose_the_versioned_aim_before_weaving() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let (mut world, _) = tests::test_world();
        world.game_state.simulation_version = version;
        let mut bytes = Vec::new();
        let pos = (22 << 16) | 18;
        tests::insert_wall_at_team(&world, pos, 216, 2, 320.0);
        let mut foe = tests::enemy_unit(104);
        foe.x = 168.0;
        foe.y = 110.0;
        world.enemies.insert(104, foe);
        for kind in [37, 42, 32, 56, 97] {
            let b = bullet_stats(kind).unwrap();
            let collision = bullet_collision(kind);
            for aim in [Some(pos), None] {
                let id = 4_000_000 + kind as i32;
                let mut p = tests::lightning_test_projectile(id, kind, 240.0);
                p.source_x = 42.0;
                p.source_y = 128.0;
                p.aim_x = if aim.is_some() { 176.0 } else { 168.0 };
                p.aim_y = if aim.is_some() { 144.0 } else { 119.0 };
                p.enemy_target_position = aim;
                p.homing_power = b.homing_power;
                p.homing_delay = b.homing_delay;
                p.homing_range = b.homing_range;
                p.collides_air = collision.air;
                p.collides_ground = collision.ground;
                p.heals = b.heal_percent > 0.0;
                p.launch_motion(&world, id, 0.0, 1.0, (0.0, 0.0));
                let updates = (p.total_ticks.ceil() as i32 - 1).clamp(0, 10);
                bytes.write_s(kind).unwrap();
                bytes.write_i(id).unwrap();
                bytes.write_f(p.aim_x).unwrap();
                bytes.write_f(p.aim_y).unwrap();
                bytes.write_i(updates).unwrap();
                world.projectiles.insert(id, p);
                for _ in 1..=updates {
                    simulate_projectiles(&world, &NOOP, 1.0);
                    sample(&mut bytes, &world.projectiles.get(&id).unwrap());
                }
                world.projectiles.remove(&id);
            }
        }
        save(&format!("bullet-aim-{}.bin", version.name()), bytes);
    }
}

#[test]
fn artillery_over_multiple_core_cells_matches_the_shot_and_blast_radius() {
    let (mut world, _) = tests::test_world();
    world.core_position = (15 << 16) | 16;
    let mut data = Vec::new();
    for volley in [
        enemy_projectile_volley(2).unwrap(),
        enemy_projectile_volley(17).unwrap(),
        ANTUMBRA_MISSILE,
        enemy_projectile_volley(34).unwrap(),
    ] {
        for dx in [56, 64, 72, 80, 88, 96, 100, 104, 112] {
            for mount in [-volley.mount_offset, volley.mount_offset] {
                *world.game_state.core_health.write() = 6000.0;
                world.enemies.insert(
                    11,
                    EnemyUnit {
                        id: 11,
                        unit_type: 35,
                        team: 1,
                        x: 120.0,
                        y: 138.0,
                        elevation: 1.0,
                        health: 350.0,
                        status_effect: -1,
                        ..Default::default()
                    },
                );
                let id = spawn_enemy_projectile(
                    &world,
                    &NOOP,
                    -1,
                    None,
                    true,
                    volley,
                    120.0 + dx as f32,
                    128.0,
                    120.0,
                    128.0,
                    mount,
                    0,
                );
                let p = world.projectiles.get(&id).unwrap();
                data.write_s(p.bullet_id).unwrap();
                data.write_i(id).unwrap();
                for n in [p.source_x, p.source_y, p.total_ticks] {
                    data.write_f(n).unwrap();
                }
                drop(p);
                let mut ticks = 0;
                while world.projectiles.contains_key(&id) {
                    ticks += 1;
                    assert!(ticks < 120);
                    simulate_projectiles(&world, &NOOP, 1.0);
                }
                // The reference samples after the first Time.update
                // following detonation. Resolve its tile damage first.
                crate::network::combat::advance_destruction(&world, &NOOP, 1.);
                data.write_i(ticks).unwrap();
                data.write_f(*world.game_state.core_health.read()).unwrap();
                let target = world.enemies.get(&11).unwrap();
                for n in [target.health, target.velocity_x, target.velocity_y] {
                    data.write_f(n).unwrap();
                }
            }
        }
    }
    save("bullet-artillery.bin", data);
}

#[test]
fn flak_arms_on_interval_and_detonates_after_the_delay() {
    let (world, _) = tests::test_world();
    let mut data = Vec::new();
    let mut cases = 0;
    for kind in (0..202).filter(|&id| bullet_stats(id).unwrap().flak_range > 0.0) {
        for launched in [0.0, 240.0] {
            *world.game_state.simulation_time.write() = launched;
            for unit in [0, 35] {
                for x in [90.0, 130.0, 206.0] {
                    let mut foe = tests::enemy_unit(1);
                    foe.x = x;
                    foe.y = 128.0;
                    foe.unit_type = unit;
                    foe.elevation = if unit == 35 { 1.0 } else { 0.0 };
                    world.enemies.insert(1, foe);
                    let id = 4_000_000 + cases;
                    let mut p = tests::lightning_test_projectile(id, kind, x);
                    p.team = 1;
                    p.source_x = 80.0;
                    p.source_y = 128.0;
                    p.lifetime_scale = 1.0;
                    p.launch_motion(&world, id, 0.0, 1.0, (0.0, 0.0));
                    let mut ticks = 0;
                    while p.remaining_ticks > 0.0 {
                        *world.game_state.simulation_time.write() = launched + ticks as f32;
                        p.advance_motion(&world, 1.0, None);
                        ticks += 1;
                        assert!(ticks <= 80);
                    }
                    if kind == 56 && x == 130.0 {
                        assert_eq!(ticks, 12);
                    }
                    data.write_s(kind).unwrap();
                    data.write_i(id).unwrap();
                    data.write_f(launched).unwrap();
                    data.write_s(unit).unwrap();
                    data.write_f(x).unwrap();
                    data.write_i(ticks).unwrap();
                    cases += 1;
                }
            }
        }
    }
    assert_eq!(cases, 132);
    save("bullet-flak.bin", data);
}
