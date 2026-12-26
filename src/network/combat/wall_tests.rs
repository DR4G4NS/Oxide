use super::*;
use crate::game::content::{block_health, block_stats};
use crate::network::buildings::snapshot::encode_shield_wall_sync;
use crate::network::outbound::NOOP;

const POSITION: i32 = (16 << 16) | 16;

fn save(name: &str, bytes: Vec<u8>) {
    if let Some(dir) = std::env::var_os("OXIDE_WALL_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join(name), bytes).unwrap();
    }
}

fn wall(world: &DynamicWorld, block: i16) {
    tests::insert_wall_at_team(world, POSITION, block, 2, block_health(block));
    world.tiles.get_mut(&POSITION).unwrap().shield = block_stats(block).shield_health;
}

#[test]
fn wall_damage_deflection_and_return_lightning_match_the_contact_tick() {
    let (world, _) = tests::test_world();
    let mut data = Vec::new();
    let (mut hits, mut returns, mut reflected) = (0, 0, 0);
    for block in [216, 224, 225, 226, 227, 235, 237, 240, 241, 242, 243, 244] {
        for (sx, sy, damage) in [
            (91.0, 128.0, 9.0),
            (128.0, 97.0, 2.0),
            (200.0, 128.0, 20.0),
            (128.0, 160.0, 64.0),
        ] {
            for seed in [0, 1, 2, 3, 97, 99, 101, 105, 1111, 1234] {
                world.projectiles.clear();
                *world.game_state.core_health.write() = 1100.0;
                wall(&world, block);
                world.tiles.get_mut(&POSITION).unwrap().transport_progress = 1.0;
                world
                    .game_state
                    .extras
                    .destruction
                    .lock()
                    .rand
                    .set_seed(seed);
                let mut volley = enemy_projectile_volley(0).unwrap();
                volley.direct_damage = damage;
                let id = spawn_allied_unit_projectile(
                    &world,
                    &NOOP,
                    0,
                    -1,
                    Some(POSITION),
                    volley,
                    sx,
                    sy,
                    128.0,
                    128.0,
                    0,
                );
                let mut ticks = 0;
                while world.projectiles.get(&id).is_some_and(|b| b.team == 1) {
                    ticks += 1;
                    simulate_projectiles(&world, &NOOP, 1.0);
                    assert!(ticks <= 60);
                }
                let t = world.tiles.get(&POSITION).unwrap();
                assert!(
                    t.health < block_health(block) || t.shield < block_stats(block).shield_health,
                    "wall {block} took no damage"
                );
                data.write_s(block).unwrap();
                for n in [sx, sy, damage] {
                    data.write_f(n).unwrap();
                }
                data.write_l(seed).unwrap();
                data.write_i(ticks).unwrap();
                data.write_f(t.health).unwrap();
                data.write_f(t.shield).unwrap();
                data.write_f(*world.game_state.core_health.read()).unwrap();
                drop(t);
                let ret = world.projectiles.iter().filter(|b| *b.key() != id).count();
                returns += ret;
                data.write_i(ret as i32).unwrap();
                if let Some(shot) = world.projectiles.get(&id) {
                    reflected += 1;
                    assert_eq!(shot.team, 2);
                    assert_eq!(shot.source_position, Some(POSITION));
                    data.write_bool(true).unwrap();
                    let m = shot.motion.unwrap();
                    for n in [m.x, m.y, m.vx, m.vy, m.age] {
                        data.write_f(n).unwrap();
                    }
                } else {
                    data.write_bool(false).unwrap();
                }
                data.write_l(world.game_state.extras.destruction.lock().rand.next_long())
                    .unwrap();
                hits += 1;
            }
        }
    }
    assert_eq!(hits, 480);
    assert!(reflected > 0 && returns > 0);
    save("wall-hits.bin", data);
}

#[test]
fn shield_charge_break_pause_and_regeneration_across_sync_boundaries() {
    let (world, _) = tests::test_world();
    let mut data = Vec::new();
    wall(&world, 244);
    let mut power = HashMap::new();
    let mut low = 0.0;
    for tick in 1..=1440 {
        let efficiency = match tick {
            1..=80 | 801..=820 => 0.0,
            640..=800 => 0.5,
            _ => 1.0,
        };
        power.insert(POSITION, efficiency);
        crate::network::economy::simulate_shield_walls(&world, 1.0, &power);
        let damage = match tick {
            1 => 55.0,
            85 => 720.0,
            104 => 400.0,
            294 => 65.0,
            880 => 88.0,
            _ => 0.0,
        };
        if damage > 0.0 {
            damage_building(&world, POSITION, damage).unwrap();
        }
        let t = world.tiles.get(&POSITION).unwrap();
        for n in [
            efficiency,
            damage,
            t.health,
            t.shield,
            t.production_progress,
        ] {
            data.write_f(n).unwrap();
        }
        if tick == 104 {
            assert_eq!(t.shield, 0.0);
            assert_eq!(t.production_progress, 600.0);
        }
        if tick == 704 {
            assert_eq!(t.shield, 0.0);
            assert_eq!(t.production_progress, 0.0);
        }
        if tick == 705 {
            low = t.shield;
        }
        if tick == 1440 {
            assert_eq!(t.shield, 900.0);
        }
        if tick % 360 == 0 {
            let mut frame = Vec::new();
            encode_shield_wall_sync(&mut frame, &t, &power).unwrap();
            data.write_i(frame.len() as i32).unwrap();
            data.extend_from_slice(&frame);
        }
    }
    assert_eq!(low, 1.0);
    save("shield-wall.bin", data);
}

#[test]
fn mine_trigger_uses_rounded_tiles_ground_state_and_the_bullet_phase() {
    let (world, _) = tests::test_world();
    let mut data = Vec::new();
    let mut triggers = 0;
    for now in [0.0, 79.0, 80.0, 240.0] {
        for (kind, elevation) in [(0, 0.0), (5, 0.0), (5, 0.3), (15, 1.0), (49, 0.0)] {
            for dx in [-4.01, -4.0, -3.99, 0.0, 3.99, 4.0, 7.99] {
                world.projectiles.clear();
                *world.game_state.simulation_time.write() = now;
                world
                    .game_state
                    .extras
                    .destruction
                    .lock()
                    .rand
                    .set_seed(1111);
                tests::insert_wall_at_team(&world, POSITION, 250, 1, 50.0);
                let mut u = tests::enemy_unit(1);
                u.x = 128.0 + dx;
                u.y = 128.0;
                u.unit_type = kind;
                u.elevation = elevation;
                u.health = 500.0;
                world.enemies.insert(1, u);
                crate::network::economy::simulate_shock_mines(&world, &NOOP, 1.0);
                let mine = world.tiles.get(&POSITION).unwrap().health;
                triggers += i32::from(mine < 50.0);
                data.write_f(now).unwrap();
                data.write_s(kind).unwrap();
                data.write_f(elevation).unwrap();
                data.write_f(dx).unwrap();
                data.write_f(mine).unwrap();
                data.write_i(world.projectiles.len() as i32).unwrap();
                simulate_projectiles(&world, &NOOP, 1.0);
                data.write_f(world.enemies.get(&1).unwrap().health).unwrap();
                data.write_i(world.projectiles.len() as i32).unwrap();
                data.write_l(world.game_state.extras.destruction.lock().rand.next_long())
                    .unwrap();
            }
        }
    }
    assert_eq!(triggers, 16);
    save("mine-hits.bin", data);
}
