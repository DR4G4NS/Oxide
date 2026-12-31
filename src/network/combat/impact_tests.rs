//! Isolated BulletType contacts. Unlike autonomous volleys these cases
//! include ammunition which a particular turret might never select.
use super::{
    destruction::begin_unit_frame,
    secondary::{Owner, Shot},
    simulate_projectiles, tests, Writes,
};
use crate::{
    compat_target::SimulationVersion,
    game::bullet_catalog::{bullet_collision, bullet_stats},
    network::{outbound::NOOP, units::StatusContainer},
};

const WALL: i32 = (15 << 16) | 15;
const STEPS: i32 = 6;

#[test]
fn registered_rounds_cross_air_ground_armor_shields_and_allied_walls() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        trace(version);
    }
}

fn trace(version: SimulationVersion) {
    let mut data = Vec::new();
    let (mut kinds, mut hits, mut repairs) = (0, 0, 0);
    for kind in 1..=201 {
        let b = bullet_stats(kind).unwrap();
        let c = bullet_collision(kind);
        // Dedicated comparisons cover beam cutoffs, carrier guidance,
        // cargo, point defense and virtual repair/build weapons.
        if matches!(kind, 4 | 5 | 19 | 50 | 54 | 55 | 58 | 59 | 91 | 108..=112)
            || b.spawn_unit >= 0
            || b.frag_bullet >= 0 && bullet_stats(b.frag_bullet).unwrap().spawn_unit >= 0
            || b.continuous_length
                + b.laser_length
                + b.shrapnel_length
                + b.sap_length
                + b.rail_length
                > 0.
            || !(c.collides || b.splash_damage > 0. || b.lightning_bullet)
        {
            continue;
        }
        kinds += 1;
        for mode in 0..5u8 {
            let (mut w, _) = tests::test_world();
            w.game_state.simulation_version = version;
            *w.game_state.core_health.write() = 0.;
            let ally = mode == 4;
            let hp = if ally { 80. } else { 10000. };
            if mode < 3 {
                let mut u = tests::enemy_unit(43);
                u.x = 120.;
                u.y = 120.;
                u.health = hp;
                u.shield = if mode == 2 { 0. } else { 9. };
                if mode == 1 {
                    u.unit_type = 15;
                    u.elevation = 1.;
                }
                if mode == 2 {
                    u.unit_type = 3;
                }
                StatusContainer::refresh_status_aggregate(&mut u);
                w.enemies.insert(u.id, u);
            } else {
                tests::insert_wall_at_team(&w, WALL, 216, if ally { 1 } else { 2 }, hp);
            }
            *w.game_state.simulation_time.write() = 240.;
            let seed = 1111 + i64::from(kind);
            w.game_state.extras.destruction.lock().rand.set_seed(seed);
            let damage = if b.damage == 0. && matches!(kind, 1..=3 | 16 | 102 | 131 | 198) {
                Some(16.)
            } else {
                None
            };
            let x = if b.speed > 1. { 115.5 } else { 119. };
            let id = Shot {
                owner: Owner::team(1),
                kind,
                at: (x, 120.),
                angle: 0.,
                speed: 1.,
                life: 1.,
                damage,
            }
            .create(&w, &NOOP)
            .unwrap();
            data.write_s(kind).unwrap();
            data.write_b(mode).unwrap();
            data.write_f(x).unwrap();
            data.write_f(damage.unwrap_or(-1.)).unwrap();
            data.write_i(id).unwrap();
            for tick in 1..=STEPS {
                *w.game_state.simulation_time.write() = (240 + tick) as f32;
                begin_unit_frame(&w, &NOOP, 1.);
                simulate_projectiles(&w, &NOOP, 1.);
                let health = if mode < 3 {
                    let u = w.enemies.get(&43).unwrap();
                    if tick == 1 {
                        match (kind, mode) {
                            (100, 1) => assert_eq!(u.health, 9715.75),
                            (101, 1) => assert_eq!(u.health, 9993.0),
                            (196, 1) => assert_eq!(u.health, 9791.5),
                            (197, 1) => assert_eq!(u.health, 9979.0),
                            (199, _) => assert!(u.velocity_x > 0.),
                            _ => {}
                        }
                    }
                    for v in [u.shield, u.velocity_x, u.velocity_y] {
                        data.write_f(v).unwrap();
                    }
                    for effect in 1..=22 {
                        let duration = u.statuses.iter().find(|s| s.effect == effect).map_or_else(
                            || {
                                if u.status_effect == effect {
                                    u.status_duration
                                } else {
                                    0.
                                }
                            },
                            |s| s.time,
                        );
                        data.write_f(duration).unwrap();
                    }
                    u.health
                } else {
                    w.tiles.get(&WALL).map_or(0., |b| b.health)
                };
                data.write_f(health).unwrap();
                if tick == STEPS {
                    hits += usize::from(health < hp);
                    repairs += usize::from(health > hp);
                }
                let mut live = w
                    .projectiles
                    .iter()
                    .map(|q| q.bullet_id)
                    .collect::<Vec<_>>();
                live.sort_unstable();
                data.write_s(live.len() as i16).unwrap();
                for q in live {
                    data.write_s(q).unwrap();
                }
                data.write_l(
                    w.game_state
                        .extras
                        .destruction
                        .lock()
                        .rand
                        .clone()
                        .next_long(),
                )
                .unwrap();
            }
        }
    }
    eprintln!(
        "{} kinds={kinds} hits={hits} repairs={repairs}",
        version.name()
    );
    assert_eq!((kinds, hits, repairs), (154, 444, 10));
    if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join(format!("impact-{}.bin", version.name())),
            data,
        )
        .unwrap();
    }
}
