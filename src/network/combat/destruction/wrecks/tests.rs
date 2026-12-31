use super::super::super::{
    advance_destruction,
    damage::{apply_splash_damage_filtered, damage_armored_unit},
    simulate_projectiles,
    tests::{lightning_test_projectile, test_world},
};
use crate::compat_target::SimulationVersion;
use crate::{
    game::{
        content::unit_movement,
        unit_types::{unit_stats, UNIT_STATS},
    },
    network::{
        codec::Writes,
        outbound::FrameEmit,
        protocol::{UNIT_DEATH_PACKET_ID, UNIT_DESPAWN_PACKET_ID, UNIT_DESTROY_PACKET_ID},
        units::spawn_unit_world,
    },
};
use std::cell::RefCell;

#[derive(Default)]
struct Packets(RefCell<Vec<u8>>);

impl FrameEmit for Packets {
    fn broadcast(&self, frame: Vec<u8>) {
        if matches!(
            frame[2],
            UNIT_DEATH_PACKET_ID | UNIT_DESTROY_PACKET_ID | UNIT_DESPAWN_PACKET_ID
        ) {
            self.0.borrow_mut().push(frame[2]);
        }
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

fn values(out: &mut Vec<u8>, data: &[f32]) {
    for &v in data {
        out.write_f(v).unwrap();
    }
}

#[test]
fn falling_aircraft_take_direct_and_splash_damage_until_the_wreck_limit() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut trace = vec![];
        let mut counts = [0; 6];
        for kind in 0..UNIT_STATS.len() as i16 {
            let stats = unit_stats(kind).unwrap();
            if !stats.create_wreck || !unit_movement(kind).flying {
                continue;
            }
            counts[0] += 1;
            for mode in 0..8 {
                counts[1] += 1;
                let (mut w, _) = test_world();
                w.game_state.simulation_version = version;
                *w.game_state.core_health.write() = 0.;
                let sink = Packets::default();
                let scale = if mode % 2 == 0 { 1. } else { 1.5 };
                w.wave_rules.write().unit_health_multiplier = scale;
                w.wave_rules.write().unit_crash_damage_multiplier = 0.;
                let id = spawn_unit_world(&w, kind, 1, 160., 160., 0.).unwrap();
                let (vx, vy) = if mode == 0 {
                    (0., 0.)
                } else if mode % 2 == 0 {
                    (0.3125, -0.15625)
                } else {
                    (-0.84375, 0.09375)
                };
                {
                    let mut u = w.enemies.get_mut(&id).unwrap();
                    u.shield = 0.;
                    u.elevation = 1.;
                    u.velocity_x = vx;
                    u.velocity_y = vy;
                }
                let orphan = kind == 62 && mode == 0;
                if kind == 62 && !orphan {
                    let pos = (6 << 16) | 6;
                    w.tiles.insert(
                        pos,
                        crate::network::world::DynamicTile {
                            position: pos,
                            block: 393,
                            team: 1,
                            health: 1000.,
                            generation: 7,
                            ..Default::default()
                        },
                    );
                    w.game_state.extras.assembler_drones.lock().insert(
                        pos,
                        crate::state::game_state::AssemblerDroneBind {
                            unit_ids: vec![id],
                            progress: 0.,
                        },
                    );
                }
                let initial =
                    stats.health * scale * (if mode == 1 { 1.625 } else { 1.005 }) + stats.armor;
                trace.write_s(kind).unwrap();
                trace.write_b(mode).unwrap();
                values(&mut trace, &[scale, vx, vy, initial]);
                w.game_state.extras.destruction.lock().rand.set_seed(311);
                damage_armored_unit(&w, &sink, id, initial, 1., -1, 0.);
                assert!(!w.enemies.contains_key(&id));
                assert_eq!(&*sink.0.borrow(), &[UNIT_DEATH_PACKET_ID]);
                let mut serial = 4500;
                let mut elapsed = 0.;
                for tick in 1..=128 {
                    counts[2] += 1;
                    let dt = if mode % 3 == 0 {
                        [0.5, 1.25, 0.75, 2.][tick % 4]
                    } else {
                        1.
                    };
                    trace.write_f(dt).unwrap();
                    elapsed += dt;
                    *w.game_state.simulation_time.write() = elapsed;
                    let (x, y) = {
                        let q = w.game_state.extras.destruction.lock();
                        let body = &q.wrecks[0];
                        (body.unit.x, body.unit.y)
                    };
                    let shots = match (mode, tick) {
                        (2, 2)
                        | (2, 5)
                        | (3, 3)
                        | (3, 6)
                        | (3, 9)
                        | (3, 12)
                        | (6, 3)
                        | (6, 4)
                        | (6, 5)
                        | (7, 53) => 1,
                        (5, 4) => 3,
                        _ => 0,
                    };
                    trace.write_b(shots).unwrap();
                    for index in 0..shots {
                        let team = if (mode == 3 && tick == 3) || (mode == 5 && index == 1) {
                            1
                        } else {
                            2
                        };
                        let (sx, sy) = if mode == 6 {
                            (x - 0.5 * unit_movement(kind).hit_size - 4., y + 0.125)
                        } else {
                            (x, y)
                        };
                        let damage = stats.health * scale * 0.16 + stats.armor;
                        serial += 1;
                        let mut p = lightning_test_projectile(serial, 6, 0.);
                        p.source_x = sx;
                        p.source_y = sy;
                        p.team = team;
                        p.damage = damage;
                        p.launch_motion(&w, serial, 0., 1., (0., 0.));
                        w.projectiles.insert(serial, p);
                        counts[3] += 1;
                        trace.write_b(team).unwrap();
                        values(&mut trace, &[sx, sy, damage]);
                    }
                    let landed = advance_destruction(&w, &sink, dt);
                    assert_eq!(
                        landed,
                        w.game_state.extras.destruction.lock().wrecks.is_empty()
                    );
                    if mode == 4 && (3..=6).contains(&tick) {
                        let damage = stats.health * scale * 0.13 + stats.armor;
                        let sx = x - 3.5;
                        trace.write_bool(true).unwrap();
                        values(&mut trace, &[sx, y, damage]);
                        apply_splash_damage_filtered(
                            &w, &sink, 2, sx, y, damage, 24., 1., -1, 0., 1., true, false, None,
                        );
                        counts[4] += 1;
                    } else {
                        trace.write_bool(false).unwrap();
                    }
                    simulate_projectiles(&w, &sink, dt);
                    trace.write_i(w.projectiles.len() as i32).unwrap();
                    let state = w.game_state.extras.destruction.lock();
                    trace.write_bool(!state.wrecks.is_empty()).unwrap();
                    if let Some(u) = state.wrecks.first() {
                        values(
                            &mut trace,
                            &[u.unit.x, u.unit.y, u.vx, u.vy, u.elevation, u.health],
                        );
                        assert_eq!(sink.0.borrow().len(), 1);
                    } else {
                        counts[5] += usize::from(elapsed < 54.);
                        break;
                    }
                }
                assert_eq!(
                    &*sink.0.borrow(),
                    &[
                        UNIT_DEATH_PACKET_ID,
                        if orphan {
                            UNIT_DESPAWN_PACKET_ID
                        } else {
                            UNIT_DESTROY_PACKET_ID
                        }
                    ]
                );
                assert_eq!(w.game_state.game_stats.read().enemy_units_destroyed, 0);
            }
        }
        if let Some(dir) = std::env::var_os("OXIDE_WRECK_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("wrecks-{}.bin", version.name())),
                trace,
            )
            .unwrap();
        }
        assert_eq!(counts, [21, 168, 3702, 256, 84, 110]);
    }
}

#[test]
fn overlapping_crashes_separate_carried_charge_item_waves_and_enemy_shields() {
    use crate::game::content::block_stats;
    use crate::network::{
        combat::{
            force::{force_broken, set_force_broken},
            kill_enemy,
        },
        world::{CarriedBuildPayload, CarriedPayload, DynamicTile},
    };
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut trace = vec![];
        let mut counts = [0; 6];
        let mut lightning = 0;
        let mut original = counts;
        for n in 0..96usize {
            if n == 32 {
                original = counts;
                counts = [0; 6];
            }
            let cohort = (n / 32) as u8;
            trace.write_b(cohort).unwrap();
            let (mut w, _) = test_world();
            w.game_state.simulation_version = version;
            let out = Packets::default();
            *w.game_state.core_health.write() = 0.;
            let shield = n % 2 == 1;
            let payloads = n & 2 != 0;
            let damage = n & 4 != 0;
            let crash = if n & 8 == 0 { 1. } else { 0. };
            let half = n & 16 != 0;
            {
                let mut rules = w.wave_rules.write();
                rules.unit_payload_explode = payloads;
                rules.damage_explosions = damage;
                rules.unit_crash_damage_multiplier = crash;
            }
            counts[0] += 1;
            for q in [shield, payloads, damage] {
                trace.write_bool(q).unwrap();
            }
            trace.write_f(crash).unwrap();
            let pos = (10 << 16) | 20;
            if shield {
                let mut t = DynamicTile {
                    block: 249,
                    position: pos,
                    health: 360.,
                    team: 2,
                    enabled: true,
                    transport_progress: 1.,
                    ammo_units: 1.,
                    ..Default::default()
                };
                set_force_broken(&mut t, false);
                w.tiles.insert(pos, t);
            }
            w.floors.fill(33);
            let origin = match cohort {
                0 => (160., 164.),
                1 => (132., 151.),
                _ => (193., 170.),
            };
            let target = spawn_unit_world(&w, 0, 2, origin.0, origin.1, 0.).unwrap();
            values(&mut trace, &[origin.0, origin.1]);
            w.enemies.get_mut(&target).unwrap().health = 8000.;
            let mut ids = vec![];
            for i in 0..2 {
                if cohort != 0 && i + 1 != cohort {
                    continue;
                }
                let x = if i == 0 { 148. } else { 172. };
                let elevation = if i == 0 {
                    0.125
                } else if half {
                    0.35
                } else {
                    0.25
                };
                let id = spawn_unit_world(&w, 23, 1, x, 160., 0.).unwrap();
                ids.push(id);
                let mut u = w.enemies.get_mut(&id).unwrap();
                u.elevation = elevation;
                let stack = if i == 0 {
                    14
                } else if half {
                    12
                } else {
                    15
                };
                u.items = vec![(stack, 26)];
                let block = if i == 0 { 306 } else { 345 };
                let level = if half { 0.375 } else { 1. };
                let mut t = DynamicTile {
                    block,
                    team: 1,
                    ..Default::default()
                };
                if i == 0 {
                    t.power_stored = level * block_stats(block).power_capacity;
                } else {
                    t.inventory = vec![(14, 20)];
                }
                u.payloads.push(CarriedPayload::Build(CarriedBuildPayload {
                    tile: t,
                    version: 0,
                    sync: vec![],
                }));
                values(&mut trace, &[x, elevation]);
                trace.write_s(stack).unwrap();
                trace.write_s(block).unwrap();
                trace.write_f(level).unwrap();
            }
            {
                let mut queue = w.game_state.extras.destruction.lock();
                queue.rand.set_seed(7736);
                queue.next_lightning = lightning;
            }
            for id in ids {
                kill_enemy(&w, &out, id);
            }
            let mut seen = 0;
            for tick in 0..96 {
                let dt = if half { 0.5 } else { 1. };
                trace.write_f(dt).unwrap();
                *w.game_state.simulation_time.write() += dt;
                if cohort != 0 {
                    crate::network::units::collision::sample_motion(&w, dt);
                }
                advance_destruction(&w, &out, dt);
                if matches!(tick, 4 | 16 | 32 | 54 | 63 | 79) {
                    crate::network::combat::checkpoint::replay::interrupt(&w);
                }
                if cohort != 0 {
                    steer(&w, &out, target, cohort, tick, dt, &mut trace);
                }
                counts[1] += 1;
                let queue = w.game_state.extras.destruction.lock();
                trace.write_b(queue.wrecks.len() as u8).unwrap();
                for u in &queue.wrecks {
                    counts[2] += 1;
                    values(&mut trace, &[u.unit.x, u.unit.y, u.vx, u.vy, u.health]);
                }
                trace.write_l(queue.rand.clone().next_long()).unwrap();
                drop(queue);
                let target = w.enemies.get(&target).unwrap();
                values(
                    &mut trace,
                    &[target.health, target.velocity_x, target.velocity_y],
                );
                counts[3] += usize::from(target.health < 8000.);
                drop(target);
                if shield {
                    let t = w.tiles.get(&pos).unwrap();
                    assert!(!force_broken(&t));
                    trace.write_f(t.production_progress).unwrap();
                    counts[4] += usize::from(t.production_progress > 0.);
                }
                let mut shots: Vec<_> = w.projectiles.iter().map(|p| *p.key()).collect();
                shots.sort_unstable();
                trace.write_i(shots.len() as i32).unwrap();
                trace.write_i(seen as i32).unwrap();
                for id in shots.iter().skip(seen) {
                    let p = w.projectiles.get(id).unwrap();
                    counts[5] += 1;
                    trace.write_s(p.bullet_id).unwrap();
                    values(
                        &mut trace,
                        &[p.damage, p.total_ticks, p.source_x, p.source_y],
                    );
                }
                seen = shots.len();
            }
            let queue = w.game_state.extras.destruction.lock();
            assert!(queue.wrecks.is_empty() && queue.effects.is_empty());
            lightning = queue.next_lightning;
            let expected: &[u8] = if cohort == 0 {
                &[
                    UNIT_DEATH_PACKET_ID,
                    UNIT_DEATH_PACKET_ID,
                    UNIT_DESTROY_PACKET_ID,
                    UNIT_DESTROY_PACKET_ID,
                ]
            } else {
                &[UNIT_DEATH_PACKET_ID, UNIT_DESTROY_PACKET_ID]
            };
            assert_eq!(&**out.0.borrow(), expected);
        }
        if let Some(dir) = std::env::var_os("OXIDE_WRECK_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("falling-cargo-{}.bin", version.name())),
                trace,
            )
            .unwrap();
        }
        assert_eq!(original, [32, 3072, 1120, 1097, 692, 362]);
        assert_eq!(counts, [64, 6144, 1120, 3008, 1256, 368]);
    }
}

fn steer(
    w: &crate::network::world::DynamicWorld,
    out: &Packets,
    id: i32,
    cohort: u8,
    tick: usize,
    dt: f32,
    data: &mut Vec<u8>,
) {
    use crate::network::{
        combat::terrain_drag,
        units::{integrate_world_velocity, steering, StatusContainer},
    };
    let mut u = w.enemies.get(&id).unwrap().clone();
    let goal = if (cohort == 1) == (tick < 48) {
        (210., 171.)
    } else {
        (110., 151.)
    };
    let status = match tick {
        0 => 2,
        12 => 9,
        31 => 1,
        49 => 14,
        64 => 6,
        _ => 0,
    };
    values(data, &[goal.0, goal.1]);
    data.write_b(status as u8).unwrap();
    if status != 0 {
        u.apply_status(status, 36.);
    }
    let drag = terrain_drag(w, &u);
    integrate_world_velocity(w, out, &mut u, dt, drag);
    u.tick_statuses(dt);
    steering::approach(w, &mut u, goal, 0., 30., false, dt);
    let agg = u.status_aggregate();
    values(data, &[u.x, u.y, agg.speed, agg.health, agg.reload]);
    w.enemies.insert(id, u);
}

#[path = "duel.rs"]
mod duel;
