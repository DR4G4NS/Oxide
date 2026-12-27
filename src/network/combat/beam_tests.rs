use super::{
    secondary::{Owner, Shot},
    simulate_projectiles, tests, world_to_tile, Writes,
};
use crate::compat_target::SimulationVersion;
use crate::game::bullet_catalog::bullet_stats;
use crate::network::outbound::NOOP;

#[test]
fn beams_compare_piercing_cutoffs_absorption_sap_and_pulse_timing() {
    for v in [SimulationVersion::Current, SimulationVersion::Previous] {
        trace_beams(v);
    }
}

fn trace_beams(version: SimulationVersion) {
    let (mut world, _) = tests::test_world();
    world.game_state.simulation_version = version;
    *world.game_state.core_health.write() = 0.0;
    let mut data = Vec::new();
    let mut cases = 0;
    let mut healed = 0;
    let mut hurt = 0;
    let mut absorbed = 0;
    for kind in 0..=201 {
        let Some(b) = bullet_stats(kind) else {
            continue;
        };
        if b.continuous_length + b.laser_length + b.shrapnel_length + b.sap_length + b.rail_length
            <= 0.0
        {
            continue;
        }
        for angle in [0.0f32, 18.0, 46.0, 88.8, 137.0, 180.0, 244.0, 312.0] {
            let (dy, dx) = angle.to_radians().sin_cos();
            let spot = |t: f32, r: f32| (128.0 + t * dx - r * dy, 128.0 + t * dy + r * dx);
            for (mode, block) in [216, 220, 221, 217, 216, 216, 220, 217]
                .into_iter()
                .enumerate()
            {
                if mode >= 5 && b.rail_length <= 0.0 {
                    continue;
                }
                world.projectiles.clear();
                world.enemies.clear();
                world.tiles.clear();
                world.puddles.clear();
                world.game_state.extras.rounds.lock().clear();
                world
                    .game_state
                    .extras
                    .destruction
                    .lock()
                    .rand
                    .set_seed(1111);
                *world.game_state.simulation_time.write() = 240.0;
                cases += 1;
                let (wx, wy) = spot(
                    match mode {
                        4 => 15.0,
                        5 => 110.0,
                        _ => 61.0,
                    },
                    0.0,
                );
                let pos = (world_to_tile(wx) << 16) | world_to_tile(wy);
                let team = if matches!(mode, 3 | 7) { 2 } else { 1 };
                let hp = if team == 2 { 28.0 } else { 5000.0 };
                tests::insert_wall_at_team(&world, pos, block, team, hp);
                let mut owner = tests::enemy_unit(41);
                owner.x = 128.0;
                owner.y = 128.0;
                owner.health = 12.0;
                world.enemies.insert(41, owner);
                data.write_s(kind).unwrap();
                data.write_f(angle).unwrap();
                data.write_s(block).unwrap();
                data.write_i(pos).unwrap();
                data.write_b(team).unwrap();
                data.write_f(hp).unwrap();
                for (j, r) in [-2.0, 0.0, 5.7, 7.8].into_iter().enumerate() {
                    let mut u = tests::enemy_unit(42 + j as i32);
                    (u.x, u.y) = spot(23.0 + 26.0 * j as f32, r);
                    u.team = 1;
                    u.health = if mode >= 5 && j < 2 { 12.0 } else { 5000.0 };
                    u.shield = 2.0;
                    // This probe advances only the bullet group. Unit status multipliers
                    // are sampled on the last unit update and held until the next one.
                    crate::network::units::StatusContainer::refresh_status_aggregate(&mut u);
                    data.write_f(u.x).unwrap();
                    data.write_f(u.y).unwrap();
                    data.write_f(u.health).unwrap();
                    world.enemies.insert(u.id, u);
                }
                let id = Shot {
                    owner: Owner {
                        missile: None,
                        unit: 41,
                        building: None,
                        team: 2,
                    },
                    kind,
                    at: (128.0, 128.0),
                    angle,
                    speed: 1.0,
                    life: 1.0,
                    damage: None,
                }
                .create(&world, &NOOP)
                .unwrap();
                let duration = if b.continuous_length > 0.0 {
                    b.lifetime as i32
                } else {
                    0
                };
                for tick in 0..=duration {
                    if tick > 0 {
                        simulate_projectiles(&world, &NOOP, 1.0);
                        *world.game_state.simulation_time.write() += 1.;
                    }
                    let p = world.projectiles.get(&id).map(|p| p.clone());
                    data.write_bool(p.is_some()).unwrap();
                    if let Some(p) = p {
                        data.write_f(p.damage).unwrap();
                        let length = p.motion.unwrap().beam_length;
                        data.write_f(length).unwrap();
                        if block == 220 && length > 0.0 && length < 80.0 {
                            absorbed += 1;
                        }
                    }
                    let wall = world.tiles.get(&pos).map_or(0.0, |t| t.health);
                    data.write_f(wall).unwrap();
                    let owner_hp = world.enemies.get(&41).unwrap().health;
                    data.write_f(owner_hp).unwrap();
                    if owner_hp > 12.0 || wall > hp {
                        healed += 1;
                    }
                    for key in 42..46 {
                        let u = world.enemies.get(&key);
                        data.write_bool(u.is_some()).unwrap();
                        let Some(u) = u else {
                            assert!(mode >= 5 && key < 44);
                            continue;
                        };
                        if u.health < 5000.0 {
                            hurt += 1;
                        }
                        for v in [
                            u.health,
                            u.shield,
                            u.velocity_x,
                            u.velocity_y,
                            u.status_duration,
                        ] {
                            data.write_f(v).unwrap();
                        }
                    }
                }
                let fires = world.puddles.fire_snapshot();
                data.write_i(fires.len() as i32).unwrap();
                for (pos, fire) in fires {
                    data.write_i(pos).unwrap();
                    for f in [fire.damage_timer, fire.fireball_timer, fire.spread_timer] {
                        data.write_f(f).unwrap();
                    }
                }
                data.write_l(world.game_state.extras.destruction.lock().rand.next_long())
                    .unwrap();
            }
        }
    }
    assert_eq!(cases, 952);
    assert!(healed > 100 && absorbed > 100 && hurt > 1000);
    if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join(format!("bullet-beams-{}.bin", version.name())),
            data,
        )
        .unwrap();
    }
}

#[test]
fn reused_projectiles_preserve_trail_beam_and_proximity_cooldowns() {
    let (mut world, _) = tests::test_world();
    *world.game_state.core_health.write() = 0.;
    world.floors.fill(33);
    let mut data = Vec::new();
    let clock = &world.game_state.simulation_time;
    *clock.write() = 240.;
    let deltas = [0.25, 0.75, 1., 1.5, 0.5, 2., 0.5];
    let mut inherited = [0usize; 3];
    for (n, kind) in [8, 185, 18, 185, 35, 43, 45, 185, 162, 60]
        .into_iter()
        .cycle()
        .take(320)
        .enumerate()
    {
        // Keep the pool to one instance for 319 transfers, then test
        // removal of a flak round that creates seven live fragments.
        let kind = if n == 319 { 56 } else { kind };
        let steps = 1 + (n * 11) % 7;
        data.write_s(kind).unwrap();
        data.write_b(steps as u8).unwrap();
        let mut id = 0;
        for step in 0..steps {
            let delta = deltas[(n + step) % deltas.len()];
            data.write_f(delta).unwrap();
            *clock.write() += delta;
            super::advance_destruction(&world, &NOOP, delta);
            if step == 0 {
                id = Shot {
                    owner: Owner::team(2),
                    kind,
                    at: (128., 128.),
                    angle: 0.,
                    speed: 1.,
                    life: 1.,
                    damage: None,
                }
                .create(&world, &NOOP)
                .unwrap();
                for (i, t) in world
                    .projectiles
                    .get(&id)
                    .unwrap()
                    .motion
                    .unwrap()
                    .timers
                    .iter()
                    .enumerate()
                {
                    inherited[i] += usize::from(*t > 0.);
                }
            }
            simulate_projectiles(&world, &NOOP, delta);
            let p = world.projectiles.get(&id).unwrap().motion.unwrap();
            data.write_f(p.age).unwrap();
            for t in p.timers {
                data.write_f(t).unwrap();
            }
        }
        let shot = super::contacts::intercept(&world, id, false).unwrap();
        let m = shot.motion.unwrap();
        super::secondary::on_remove(&world, &NOOP, &shot, (m.x, m.y), false);
        assert_eq!(world.projectiles.len(), if n == 319 { 7 } else { 0 });
        data.write_i(world.projectiles.len() as i32).unwrap();
        for q in world.projectiles.iter() {
            assert_eq!(q.bullet_id, 57);
            data.write_s(q.bullet_id).unwrap();
        }
    }
    assert!(inherited.iter().all(|&count| count > 300), "{inherited:?}");
    if let Some(dir) = std::env::var_os("OXIDE_RECYCLED_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("reused.bin"), data).unwrap();
    }
}
