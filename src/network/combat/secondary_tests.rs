use super::secondary::{Owner, Shot};
use super::*;
use crate::game::bullet_catalog::bullet_stats;
use crate::network::outbound::NOOP;

#[test]
fn initialized_fragments_periodic_shots_and_arcs_match_real_child_bodies() {
    let (world, _) = tests::test_world();
    let mut data = Vec::new();
    let mut cases = [0; 4];
    let mut children = 0;
    for kind in 0..202 {
        let b = bullet_stats(kind).unwrap();
        for (mode, enabled) in [
            b.frag_bullet >= 0,
            b.interval_bullet >= 0,
            b.lightning > 0,
            b.lightning_bullet,
        ]
        .into_iter()
        .enumerate()
        {
            if !enabled {
                continue;
            }
            for (seed, angle) in [(1111, 0.0), (1, 37.1), (90, 180.0), (654, 327.0)] {
                world.projectiles.clear();
                world.enemies.clear();
                world
                    .game_state
                    .extras
                    .destruction
                    .lock()
                    .rand
                    .set_seed(seed);
                let owner = Owner::team(1);
                let at = (120.0, 128.0);
                let mut parent = tests::lightning_test_projectile(0, kind, at.0);
                parent.team = 1;
                parent.shooter_id = -1;
                parent.source_x = at.0;
                parent.source_y = at.1;
                parent.target_x = at.0;
                parent.target_y = at.1;
                parent.motion = Some(BulletMotion {
                    missile_owner: None,
                    delta: (0., 0.),
                    building_multiplier: None,
                    x: at.0,
                    y: at.1,
                    vx: 0.0,
                    vy: 0.0,
                    age: 0.0,
                    weave: 0.0,
                    initial_angle: angle,
                    launched: 240.0,
                    last_interval: 0.0,
                    beam_length: 0.0,
                    detonate: None,
                    just_spawned: true,
                    keep_alive: false,
                    helix: None,
                });
                match mode {
                    0 => assert!(secondary::fragments(&world, &NOOP, owner, b, at, angle)),
                    1 => assert!(secondary::interval(&world, &NOOP, &parent, at)),
                    2 => {
                        world.game_state.extras.destruction.lock().rand.next_float();
                        lightning::strike(&world, &NOOP, owner, b, at, angle);
                    }
                    _ => {
                        let id = Shot {
                            owner,
                            kind,
                            at,
                            angle,
                            speed: 1.0,
                            life: 1.0,
                            damage: None,
                        }
                        .create(&world, &NOOP)
                        .unwrap();
                        assert!(world.projectiles.contains_key(&id));
                    }
                }
                data.write_s(kind).unwrap();
                data.write_b(mode as u8).unwrap();
                data.write_l(seed).unwrap();
                data.write_f(angle).unwrap();
                // A lightning parent can add entities while its own add() is running.
                // Group by type and preserve creation order within each type.
                let mut ids: Vec<_> = world
                    .projectiles
                    .iter()
                    .map(|p| (p.bullet_id, *p.key()))
                    .collect();
                ids.sort_unstable();
                data.write_i(ids.len() as i32).unwrap();
                children += ids.len();
                for (ty, id) in ids {
                    let p = world.projectiles.get(&id).unwrap();
                    let m = p.motion.unwrap();
                    assert_eq!(p.team, 1);
                    data.write_s(ty).unwrap();
                    for n in [
                        m.x,
                        m.y,
                        m.vx,
                        m.vy,
                        p.damage,
                        p.total_ticks,
                        p.aim_x,
                        p.aim_y,
                    ] {
                        assert!(n.is_finite());
                        data.write_f(n).unwrap();
                    }
                }
                let mut units: Vec<_> = world.enemies.iter().map(|u| *u.key()).collect();
                units.sort_unstable();
                data.write_i(units.len() as i32).unwrap();
                for id in units {
                    let u = world.enemies.get(&id).unwrap();
                    data.write_s(u.unit_type).unwrap();
                    for n in [u.x, u.y, u.rotation, u.velocity_x, u.velocity_y] {
                        data.write_f(n).unwrap();
                    }
                }
                data.write_l(world.game_state.extras.destruction.lock().rand.next_long())
                    .unwrap();
                cases[mode] += 1;
            }
        }
    }
    assert_eq!(cases, [80, 28, 44, 24]);
    assert!(children > 1000);
    if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("bullet-children.bin"), data).unwrap();
    }
}

#[test]
fn scepter_flight_hits_and_lightning_follow_the_entity_collision_phase() {
    let (world, _) = tests::test_world();
    let mut data = Vec::new();
    world
        .game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(1111);
    let mut foe = tests::enemy_unit(42);
    foe.health = 1000.0;
    foe.x = 120.0;
    foe.y = 128.0;
    world.enemies.insert(42, foe);
    for tick in 1..=37 {
        *world.game_state.simulation_time.write() = (tick - 1) as f32;
        if matches!(tick, 1 | 5 | 9) {
            Shot {
                owner: Owner::team(1),
                kind: 10,
                at: (220.0, 128.0),
                angle: 180.0,
                speed: 1.0,
                life: 1.0,
                damage: None,
            }
            .create(&world, &NOOP)
            .unwrap();
        }
        simulate_projectiles(&world, &NOOP, 1.0);
        let hp = world.enemies.get(&42).unwrap().health;
        data.write_f(hp).unwrap();
        for id in [10, 11, 1] {
            data.write_i(
                world
                    .projectiles
                    .iter()
                    .filter(|p| p.bullet_id == id)
                    .count() as i32,
            )
            .unwrap();
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("bullet-scepter.bin"), data).unwrap();
    }
    assert_eq!(world.enemies.get(&42).unwrap().health, 520.0);
}

#[test]
fn reign_fragments_do_not_repeat_when_a_piercing_round_expires() {
    let (mut world, _) = tests::test_world();
    world.core_position = (11 << 16) | 14;
    *world.game_state.core_health.write() = 1100.0;
    let mut alpha = tests::enemy_unit(43);
    alpha.team = 1;
    alpha.unit_type = 35;
    alpha.x = 138.0;
    alpha.y = 122.0;
    alpha.health = 1000.0;
    alpha.elevation = 1.0;
    world.enemies.insert(43, alpha);
    *world.game_state.simulation_time.write() = 300.0;
    for (x, y, angle) in [
        (192.21649, 133.08246, 191.55272),
        (183.78351, 90.91754, 145.82735),
    ] {
        Shot {
            owner: Owner::team(2),
            kind: 12,
            at: (x, y),
            angle,
            speed: 1.0,
            life: 1.0,
            damage: None,
        }
        .create(&world, &NOOP)
        .unwrap();
    }
    world
        .game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(1111);
    let first = world.next_projectile_id.load(Ordering::Relaxed);
    let mut data = Vec::new();
    for _ in 0..38 {
        simulate_projectiles(&world, &NOOP, 1.0);
        // CheckBurst samples the core after Time.update, including the
        // deferred tile damage from the fragments that hit this frame.
        super::advance_destruction(&world, &NOOP, 1.);
        let hp = world.enemies.get(&43).unwrap().health;
        data.write_f(hp).unwrap();
        data.write_f(*world.game_state.core_health.read()).unwrap();
        data.write_i(world.projectiles.len() as i32).unwrap();
        data.write_i(world.next_projectile_id.load(Ordering::Relaxed) - first)
            .unwrap();
    }
    if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("bullet-reign.bin"), data).unwrap();
    }
    assert_eq!(world.next_projectile_id.load(Ordering::Relaxed) - first, 9);
    assert!(world.projectiles.is_empty());
}
