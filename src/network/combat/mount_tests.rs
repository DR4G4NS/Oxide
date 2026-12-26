use super::*;
use crate::network::outbound::NOOP;

fn save(name: &str, data: Vec<u8>) {
    if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join(name), data).unwrap();
    }
}

#[test]
fn death_weapons_use_the_actual_muzzle_and_wait_for_projectile_update() {
    let (mut world, _) = tests::test_world();
    world.core_position = (34 << 16) | 34;
    let mut data = Vec::new();
    let wall = (14 << 16) | 10;
    for kind in [10, 46, 53, 55, 65, 66, 67, 68] {
        for (seed, angle) in [
            (1111, 90.0),
            (98, 0.0),
            (1, 37.0),
            (572, 185.0),
            (1080, 270.0),
        ] {
            for mode in 0..3 {
                world.enemies.clear();
                world.projectiles.clear();
                world.tiles.clear();
                *world.game_state.simulation_time.write() = 240.0;
                let mut source = tests::enemy_unit(41);
                source.unit_type = kind;
                source.x = 96.0;
                source.y = 80.0;
                source.rotation = angle;
                world.enemies.insert(41, source);
                if mode != 1 {
                    let mut target = tests::enemy_unit(42);
                    target.x = 112.0;
                    target.y = 80.0;
                    target.team = 1;
                    target.health = 5000.0;
                    world.enemies.insert(42, target);
                }
                if mode != 0 {
                    tests::insert_wall_at_team(&world, wall, 216, 1, 5000.0);
                }
                world
                    .game_state
                    .extras
                    .destruction
                    .lock()
                    .rand
                    .set_seed(seed);
                kill_enemy(&world, &NOOP, 41);
                assert!(!world.enemies.contains_key(&41));
                assert_eq!(world.projectiles.len(), 1);
                data.write_s(kind).unwrap();
                data.write_l(seed).unwrap();
                data.write_f(angle).unwrap();
                data.write_b(mode).unwrap();
                for tick in 0..=26 {
                    if tick > 0 {
                        simulate_projectiles(&world, &NOOP, 1.0);
                        *world.game_state.simulation_time.write() += 1.0;
                    }
                    let unit = world.enemies.get(&42);
                    let hp = unit.as_ref().map_or(0.0, |u| u.health);
                    let building = world.tiles.get(&wall).map_or(0.0, |t| t.health);
                    if tick == 0 {
                        if mode != 1 {
                            assert_eq!(hp, 5000.0);
                        }
                        if mode != 0 {
                            assert_eq!(building, 5000.0);
                        }
                    }
                    for f in [
                        hp,
                        unit.as_ref().map_or(0.0, |u| u.velocity_x),
                        unit.as_ref().map_or(0.0, |u| u.velocity_y),
                        building,
                    ] {
                        data.write_f(f).unwrap();
                    }
                    drop(unit);
                    let mut shots: Vec<_> = world
                        .projectiles
                        .iter()
                        .map(|p| {
                            let m = p.motion.unwrap();
                            (
                                p.bullet_id,
                                m.x,
                                m.y,
                                m.vx,
                                m.vy,
                                m.age,
                                p.total_ticks,
                                p.damage,
                            )
                        })
                        .collect();
                    shots.sort_by(|a, b| {
                        a.0.cmp(&b.0)
                            .then(a.1.total_cmp(&b.1))
                            .then(a.2.total_cmp(&b.2))
                    });
                    data.write_s(shots.len() as i16).unwrap();
                    for (kind, x, y, vx, vy, age, life, damage) in shots {
                        data.write_s(kind).unwrap();
                        for f in [x, y, vx, vy, age, life, damage] {
                            data.write_f(f).unwrap();
                        }
                    }
                    let mut splits: Vec<_> = world
                        .enemies
                        .iter()
                        .filter(|u| u.unit_type == 68)
                        .map(|u| (u.x, u.y, u.rotation, u.velocity_x, u.velocity_y))
                        .collect();
                    splits.sort_by(|a, b| a.2.total_cmp(&b.2));
                    assert_eq!(splits.len(), if kind == 67 && tick > 0 { 5 } else { 0 });
                    data.write_b(splits.len() as u8).unwrap();
                    for (x, y, a, vx, vy) in splits {
                        for f in [x, y, a, vx, vy] {
                            data.write_f(f).unwrap();
                        }
                    }
                }
                data.write_l(world.game_state.extras.destruction.lock().rand.next_long())
                    .unwrap();
            }
        }
    }
    save("bullet-death-weapons.bin", data);
}
