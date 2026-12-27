use super::*;
use crate::{
    game::unit_types::unit_stats,
    network::{
        buildings::{construction::block_footprint, placement::after_placement},
        combat::tests::{enemy_unit, insert_wall_at_team},
        units::{collision::sample_motion, StatusContainer},
    },
};
use std::collections::HashMap;

const KEYS: [i32; 3] = [(7 << 16) | 12, (8 << 16) | 20, (7 << 16) | 28];
const UNITS: usize = 12;
const LOADS: [[usize; 3]; 6] = [
    [0, 1, 0],
    [2, 14, 1],
    [12, 9, 11],
    [20, 4, 2],
    [11, 14, 2],
    [3, 22, 10],
];

fn floats(data: &mut Vec<u8>, values: &[f32]) {
    for &v in values {
        data.write_f(v).unwrap();
    }
}

fn drive(i: usize, tick: usize) -> (f32, f32) {
    let x = if (tick + 17 * i) % 160 < 80 {
        0.5
    } else {
        -0.5
    };
    let y = if (tick + 31 * i) % 192 < 96 {
        0.75
    } else {
        -0.75
    };
    (x, y)
}

fn scenario(
    data: &mut Vec<u8>,
    version: SimulationVersion,
    n: usize,
    loads: [usize; 3],
) -> [usize; 4] {
    let (mut w, _) = test_world();
    w.game_state.simulation_version = version;
    w.core_position = (3 << 16) | 3;
    let power: HashMap<_, _> = KEYS.into_iter().map(|key| (key, 1.)).collect();
    for (pos, slot) in KEYS.into_iter().zip(loads) {
        let a = &ORDNANCE[slot];
        let s = turret(a.block).unwrap();
        insert_wall_at_team(&w, pos, s.block, 1, 320.);
        let area = block_footprint(&w, pos, s.block).unwrap();
        {
            let mut tile = w.tiles.get_mut(&pos).unwrap();
            tile.occupied = area;
            store::ensure(&mut tile, s);
        }
        after_placement(&w, pos, &[0]);
        data.write_i(pos).unwrap();
        data.write_s(s.block).unwrap();
        data.write_s(a.item).unwrap();
        data.write_s(a.liquid).unwrap();
    }
    for i in 0..UNITS {
        let id = 600 + i as i32;
        let mut u = enemy_unit(id);
        let kind = [0, 1, 15, 16][(i + n) % 4];
        u.unit_type = kind;
        u.entity_class = unit_stats(kind).unwrap().entity_class;
        if kind >= 15 {
            u.elevation = 1.;
        }
        u.health = 100000.;
        u.shield = 12.;
        u.x = 135. + ((i * 13 + n * 5) % 64) as f32;
        u.y = 119. + ((i * 29 + n * 7) % 89) as f32;
        u.refresh_status_aggregate();
        data.write_s(kind).unwrap();
        floats(data, &[u.x, u.y]);
        w.enemies.insert(id, u);
        w.register_unit_group(id);
    }
    w.game_state.extras.destruction.lock().rand.set_seed(1123);
    let mut counts = [0; 4];
    for tick in 0..720 {
        *w.game_state.simulation_time.write() = (241 + tick) as f32;
        sample_motion(&w, 1.);
        crate::network::combat::mounts::advance_scheduled(&w, &NOOP, 1.);
        for i in 0..UNITS {
            let mut u = w.enemies.get(&(600 + i as i32)).unwrap().clone();
            let (x, y) = drive(i, tick);
            floats(data, &[x, y]);
            u.velocity_x = x;
            u.velocity_y = y;
            let phase = tick + 7 * i;
            let status = if phase.is_multiple_of(59) {
                [2, 9, 14, 6, 10, 1][(n + i + phase / 59) % 6]
            } else {
                0
            };
            data.write_b(status as u8).unwrap();
            if status != 0 {
                u.apply_status(status, 87.);
            }
            let drag = u.status_aggregate().drag;
            crate::network::units::integrate_world_velocity(&w, &NOOP, &mut u, 1., drag);
            u.tick_statuses(1.);
            w.enemies.insert(u.id, u);
        }
        for (pos, slot) in KEYS.into_iter().zip(loads) {
            let a = &ORDNANCE[slot];
            let mut tile = w.tiles.get_mut(&pos).unwrap();
            if a.item >= 0 {
                while store::insert(&mut tile, a.item) {}
            }
            if a.liquid >= 0 {
                store::deliver_liquid(&mut tile, turret(a.block).unwrap(), a.liquid, 1000.);
            }
        }
        crate::network::buildings::activity::simulate_active_buildings(&w, &NOOP, 1., &power);
        simulate_projectiles(&w, &NOOP, 1.);
        for pos in KEYS {
            let tile = w.tiles.get(&pos).unwrap().clone();
            let state = tile.turret.as_ref().unwrap();
            let c = &state.control;
            let target = match c.target {
                Some(store::TurretTarget::Body(ProjectileHit::Unit(id))) => id,
                None => -1,
                t => panic!("unexpected target {t:?}"),
            };
            data.write_i(target).unwrap();
            floats(
                data,
                &[
                    c.aim.0,
                    c.aim.1,
                    state.rotation,
                    tile.production_progress,
                    c.warmup,
                    tile.liquid_amount,
                ],
            );
            data.write_i(c.shots).unwrap();
            if tick == 719 {
                counts[0] += c.shots as usize;
            }
            if tick % 90 == 0 || tick == 719 {
                let mut sync = Vec::new();
                crate::network::buildings::snapshot::encode_turret_sync(
                    &mut sync,
                    &tile,
                    &power,
                    Some(&w),
                )
                .unwrap();
                data.write_i(sync.len() as i32).unwrap();
                data.extend_from_slice(&sync);
                counts[3] += 1;
            }
        }
        for i in 0..UNITS {
            let u = w.enemies.get(&(600 + i as i32)).unwrap();
            let agg = u.status_aggregate();
            floats(
                data,
                &[
                    u.x, u.y, u.health, u.shield, agg.health, agg.speed, agg.reload,
                ],
            );
            data.write_b(u.statuses.len() as u8).unwrap();
            for entry in &u.statuses {
                data.write_s(entry.effect).unwrap();
                floats(data, &[entry.time, entry.damage_time]);
            }
            for status in 0..=crate::game::status::STATUS_DYNAMIC {
                data.write_f(
                    u.statuses
                        .iter()
                        .find(|s| s.effect == status)
                        .map_or(0., |s| s.time),
                )
                .unwrap();
            }
            counts[1] += usize::from(u.statuses.len() > 1);
        }
        let order = w.game_state.extras.projectile_order.lock().clone();
        assert_eq!(order.len(), w.projectiles.len());
        counts[2] += order.len();
        data.write_i(order.len() as i32).unwrap();
        for id in order {
            let p = w.projectiles.get(&id).unwrap();
            data.write_s(p.bullet_id).unwrap();
            let m = p.motion.unwrap();
            floats(data, &[m.x, m.y, m.age, m.vx, m.vy]);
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
    counts
}

#[test]
fn automatic_turrets_predict_moving_groups_across_status_transitions_and_live_impacts() {
    for v in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut counts = [0; 4];
        for (n, loads) in LOADS.into_iter().enumerate() {
            let c = scenario(&mut data, v, n, loads);
            for (x, y) in counts.iter_mut().zip(c) {
                *x += y;
            }
        }
        assert_eq!(counts, [1822, 20829, 50367, 162], "{}", v.name());
        if let Some(dir) = std::env::var_os("OXIDE_SKIRMISH_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("skirmish-{}.bin", v.name())),
                data,
            )
            .unwrap();
        }
    }
}

#[test]
fn queued_barrels_follow_team_changes_and_expire_with_their_building_instance() {
    use crate::{
        network::{buildings::placement::change_building_team, combat::mounts::advance_scheduled},
        state::weapons::{ScheduledBarrel, ScheduledShot},
    };
    let (w, _) = test_world();
    let ammo = &ORDNANCE[3];
    let s = turret(ammo.block).unwrap();
    let barrel = s.volley(0)[1];
    assert_eq!(barrel.delay, 5.);
    for pos in KEYS {
        insert_wall_at_team(&w, pos, s.block, 1, 320.);
        let age = next_building_generation();
        {
            let mut t = w.tiles.get_mut(&pos).unwrap();
            t.generation = age;
            let state = store::ensure(&mut t, s);
            state.control.pending = 1;
            state.control.aim = (160., 160.);
        }
        after_placement(&w, pos, &[0]);
        w.game_state
            .extras
            .rounds
            .lock()
            .push(ScheduledShot::Turret(ScheduledBarrel {
                position: pos,
                generation: age,
                barrel,
                ammo,
            }));
    }
    advance_scheduled(&w, &NOOP, 4.);
    assert!(w.projectiles.is_empty());
    w.tiles.remove(&KEYS[0]);
    w.tiles.get_mut(&KEYS[1]).unwrap().generation = next_building_generation();
    assert!(change_building_team(&w, KEYS[2], 3));
    advance_scheduled(&w, &NOOP, 1.);
    assert_eq!(w.projectiles.len(), 1);
    assert_eq!(w.projectiles.iter().next().unwrap().team, 3);
    for (pos, waiting) in [(KEYS[1], 1), (KEYS[2], 0)] {
        assert_eq!(
            w.tiles
                .get(&pos)
                .unwrap()
                .turret
                .as_ref()
                .unwrap()
                .control
                .pending,
            waiting
        );
    }
    assert!(w.game_state.extras.rounds.lock().is_empty());
}
