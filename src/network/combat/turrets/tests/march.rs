use super::*;
use crate::{
    game::unit_types::unit_stats,
    network::{
        buildings::{
            activity::simulate_active_buildings, placement::after_placement,
            snapshot::encode_turret_sync,
        },
        codec::Writes,
        combat::{abilities, tests::insert_wall_at_team},
        simulation::{simulate_all_unit_statuses, simulate_allied_units},
        units::{collision::sample_motion, fresh_command_order, spawn_unit_world},
    },
};
use std::{collections::HashMap, sync::atomic::Ordering};

const TICKS: usize = 720;
const GUNS: [i32; 3] = [(46 << 16) | 32, (57 << 16) | 47, (49 << 16) | 62];
const N: usize = 12;

fn floats(out: &mut Vec<u8>, values: &[f32]) {
    for &v in values {
        out.write_f(v).unwrap();
    }
}

fn trace(
    data: &mut Vec<u8>,
    version: SimulationVersion,
    layout: usize,
    attack: bool,
    counts: &mut [usize; 12],
) {
    let (mut w, _) = test_world();
    w.game_state.simulation_version = version;
    w.width = 112;
    w.height = 112;
    w.floors = vec![33; 112 * 112];
    w.overlays = vec![0; 112 * 112];
    w.base_blocks = vec![0; 112 * 112];
    w.base_centers = vec![false; 112 * 112];
    w.sharded_unit_cap = 1000;
    let power = HashMap::new();
    for pos in GUNS {
        insert_wall_at_team(&w, pos, 349, 2, if attack { 50000. } else { 320. });
        after_placement(&w, pos, &[0]);
        data.write_i(pos).unwrap();
    }
    let mut ids = Vec::new();
    for i in 0..N {
        let j = (i * [1, 11, 5, 7][layout] + layout * 5) % N;
        let kind = [0, 5, 3, 1, 6, 5, 1, 3, 5, 0, 6, 1][j];
        let x = 185. + ((j * 31 + 13 * layout) % 63) as f32;
        let y = 268. + (j / 4) as f32 * 120. + (j % 4) as f32 * 24.;
        let id = spawn_unit_world(&w, kind, 1, x, y, 137.).unwrap();
        let hp = unit_stats(kind).unwrap().health - 50.;
        {
            let mut u = w.enemies.get_mut(&id).unwrap();
            u.health = hp;
            u.shield = 15.;
        }
        let mut order = fresh_command_order(id, 0);
        order.stances = if attack { 0 } else { 1 << 1 };
        order.target_x = Some(785.);
        order.target_y = Some(y);
        w.unit_orders.insert(id, order);
        data.write_i(id).unwrap();
        data.write_s(kind).unwrap();
        floats(data, &[x, y, hp]);
        ids.push(id);
    }
    w.game_state.extras.destruction.lock().rand.set_seed(1123);
    for tick in 1..=TICKS {
        *w.game_state.simulation_time.write() = 1000. + tick as f32;
        w.game_state
            .world_ticks
            .store(tick as u64, Ordering::Relaxed);
        sample_motion(&w, 1.);
        crate::network::combat::mounts::advance_scheduled(&w, &NOOP, 1.);
        let before: Vec<_> = ids
            .iter()
            .map(|id| {
                let u = w.enemies.get(id).unwrap();
                (u.health, u.shield, u.x)
            })
            .collect();
        simulate_all_unit_statuses(&w, &NOOP, 1.);
        simulate_allied_units(&w, &NOOP, 1.);
        abilities::after_statuses(&w, &NOOP, 1.);
        for pos in GUNS {
            let mut t = w.tiles.get_mut(&pos).unwrap();
            while store::insert(&mut t, 0) {}
        }
        simulate_active_buildings(&w, &NOOP, 1., &power);
        simulate_projectiles(&w, &NOOP, 1.);
        for (&id, (hp, shield, x)) in ids.iter().zip(before) {
            let u = w
                .enemies
                .get(&id)
                .unwrap_or_else(|| panic!("unit {id} died on tick {tick}"));
            floats(
                data,
                &[
                    u.x,
                    u.y,
                    u.velocity_x,
                    u.velocity_y,
                    u.rotation,
                    u.health,
                    u.shield,
                ],
            );
            counts[0] += 1;
            counts[1] += usize::from(u.health > hp);
            counts[2] += usize::from(u.shield > shield);
            counts[3] += usize::from(u.health < hp || u.shield < shield);
            counts[4] += usize::from(u.x != x);
            if attack {
                let kind = u.unit_type;
                drop(u);
                let weapons = w
                    .game_state
                    .extras
                    .weapons
                    .get(&id)
                    .map(|v| v.value().clone())
                    .unwrap_or_else(|| crate::state::weapons::Armament::new(kind));
                data.write_b(weapons.mounts.len() as u8).unwrap();
                for m in weapons.mounts {
                    let cmd = m.command;
                    data.write_bool(cmd.shoot).unwrap();
                    data.write_bool(cmd.rotate).unwrap();
                    data.write_bool(m.side).unwrap();
                    data.write_i(m.shots).unwrap();
                    floats(
                        data,
                        &[
                            m.reload,
                            m.rotation,
                            m.target_rotation,
                            m.warmup,
                            cmd.aim.0,
                            cmd.aim.1,
                        ],
                    );
                    counts[7] += 1;
                    counts[8] += usize::from(cmd.shoot);
                    if tick == TICKS {
                        counts[9] += m.shots as usize;
                    }
                }
            }
        }
        for pos in GUNS {
            let t = w.tiles.get(&pos).unwrap().clone();
            let c = &t.turret.as_ref().unwrap().control;
            data.write_i(match c.target {
                Some(store::TurretTarget::Body(ProjectileHit::Unit(id))) => id,
                None => -1,
                other => panic!("{other:?}"),
            })
            .unwrap();
            floats(
                data,
                &[
                    c.aim.0,
                    c.aim.1,
                    t.turret.as_ref().unwrap().rotation,
                    t.production_progress,
                ],
            );
            data.write_i(c.shots).unwrap();
            if attack {
                data.write_f(t.health).unwrap();
                counts[10] += usize::from(t.health < 50000.);
            }
            if tick == TICKS {
                counts[5] += c.shots as usize;
            }
            if tick % 90 == 0 {
                let mut sync = Vec::new();
                encode_turret_sync(&mut sync, &t, &power, Some(&w)).unwrap();
                data.write_i(sync.len() as i32).unwrap();
                data.extend_from_slice(&sync);
                counts[6] += 1;
            }
        }
        if attack {
            let order = w.game_state.extras.projectile_order.lock().clone();
            assert_eq!(order.len(), w.projectiles.len());
            counts[11] += order.len();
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
    }
}

#[test]
fn marching_squads_keep_formation_and_field_pulses_under_turret_fire() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut counts = [0; 12];
        for layout in 0..4 {
            trace(&mut data, version, layout, false, &mut counts);
        }
        assert_eq!(
            counts,
            [34560, 179, 238, 375, 34512, 409, 96, 0, 0, 0, 0, 0],
            "{}",
            version.name()
        );
        let mut firing = [0; 12];
        for layout in 0..4 {
            trace(&mut data, version, layout, true, &mut firing);
        }
        let (hits, damaged, projectiles) = match version {
            SimulationVersion::Current => (374, 7053, 75317),
            SimulationVersion::Previous => (376, 7076, 75913),
        };
        assert_eq!(
            firing,
            [
                34560,
                179,
                238,
                hits,
                34512,
                409,
                96,
                92160,
                62750,
                1836,
                damaged,
                projectiles
            ],
            "{}",
            version.name()
        );
        if let Some(dir) = std::env::var_os("OXIDE_MARCH_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("march-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}
