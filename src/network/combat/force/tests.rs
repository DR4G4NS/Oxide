use super::super::tests::{insert_wall_at_team, lightning_test_projectile, test_world};
use super::*;
use crate::{
    engine::save_io::{
        apply_msav_building_tail_revision as load, read_carried_payload,
        write_msav_building_chunk_for_version,
    },
    game::content::block_health,
    logic::{LAccess, LObject, LVar, SensorValue, WorldView},
    network::{
        buildings::{construction::block_footprint, snapshot::encode_dynamic_tile_sync},
        codec::{read_tcp_packet, Writes},
        economy::{accept_liquid, accept_logistics_item},
        outbound::NOOP,
        wire::encode_block_snapshot,
        world::CarriedPayload,
    },
};

const KEYS: [i32; 2] = [(12 << 16) | 20, (28 << 16) | 20];

fn setup(w: &DynamicWorld, key: i32, generation: u64) {
    insert_wall_at_team(w, key, FORCE.block, 1, block_health(FORCE.block));
    let footprint = block_footprint(w, key, FORCE.block).unwrap();
    let mut t = w.tiles.get_mut(&key).unwrap();
    t.generation = generation;
    t.occupied = footprint;
    set_force_broken(&mut t, true);
}

fn reload(t: &DynamicTile, chunk: &[u8]) -> DynamicTile {
    let mut bytes = vec![1, 1];
    bytes.write_s(t.block).unwrap();
    bytes.extend_from_slice(&chunk[4..]);
    let end = bytes.len();
    bytes.push(0x56);
    let mut input = std::io::Cursor::new(bytes);
    let Some(CarriedPayload::Build(p)) = read_carried_payload(&mut input).unwrap() else {
        panic!("expected carried projector")
    };
    assert_eq!(input.position() as usize, end);
    DynamicTile {
        position: t.position,
        occupied: t.occupied.clone(),
        generation: t.generation,
        ..p.tile.into_world_tile()
    }
}

fn sensors(w: &DynamicWorld, key: i32, trace: &mut Vec<u8>) {
    let view = WorldView {
        world: w,
        processor_pos: 0,
        out: &NOOP,
    };
    let target = LVar::new_obj("force", LObject::Building(key));
    for access in [
        LAccess::Efficiency,
        LAccess::Heat,
        LAccess::Shield,
        LAccess::Range,
        LAccess::Timescale,
        LAccess::Progress,
        LAccess::Ammo,
        LAccess::TotalItems,
        LAccess::TotalLiquids,
        LAccess::TotalPower,
    ] {
        trace
            .write_f(match view.sensor(&target, access) {
                SensorValue::Num(value) => value as f32,
                _ => f32::NAN,
            })
            .unwrap();
    }
}

fn barrage(w: &DynamicWorld, n: usize, tick: usize, trace: &mut Vec<u8>) -> i32 {
    w.projectiles.clear();
    w.game_state.extras.projectile_order.lock().clear();
    let ids: &[i16] = if tick == 91 || tick == 1810 {
        &[6, 6, 14, 6]
    } else if !(450..=2060).contains(&tick) && tick % 7 == 0 {
        &[6, 14, 17, 21, 131, 9, 6, 6]
    } else {
        &[]
    };
    trace.write_b(ids.len() as u8).unwrap();
    for (i, &bullet) in ids.iter().enumerate() {
        let id = 1100 + i as i32;
        let mut p = lightning_test_projectile(id, bullet, 0.);
        let (sn, cs) = (((tick * 17 + i * 41) % 360) as f32).to_radians().sin_cos();
        let radius = if i == 7 || ids.len() == 4 {
            0.
        } else {
            ((tick * 5 + n * 43 + i * 29) % 193) as f32
        };
        p.team = if i == 6 { 1 } else { 2 };
        p.damage = if ids.len() == 4 {
            if n % 3 == 0 {
                320.
            } else {
                197.
            }
        } else {
            1.25
        };
        p.source_x = if ids.len() == 4 {
            96.
        } else {
            160. + cs * radius
        };
        p.source_y = 160. + sn * radius;
        trace.write_s(bullet).unwrap();
        trace.write_b(p.team).unwrap();
        trace.write_f(p.damage).unwrap();
        let (x, y) = p.segment(0.).0;
        trace.write_f(x).unwrap();
        trace.write_f(y).unwrap();
        w.projectiles.insert(id, p);
    }
    ids.len() as i32
}

#[test]
fn projector_absorption_recovery_logic_and_reload_follow_live_consumers() {
    let mut trace = vec![];
    let mut counts = [0; 7];
    for n in 0..16usize {
        let (w, _) = test_world();
        let keys = &KEYS[..if n < 8 { 1 } else { 2 }];
        trace.write_b(keys.len() as u8).unwrap();
        for (i, &key) in keys.iter().enumerate() {
            setup(&w, key, (i + 1) as u64);
            trace.write_i(key).unwrap();
        }
        w.game_state.extras.destruction.lock().rand.set_seed(242);
        let mut power = HashMap::new();
        for tick in 1..=2400usize {
            counts[0] += 1;
            let dt = if n % 4 < 2 {
                1.
            } else {
                [1., 0.25, 2., 0.75, 1., 1.][tick % 6]
            };
            trace.write_f(dt).unwrap();
            *w.game_state.simulation_time.write() += dt;
            let cheat = n % 2 == 1 && (341..=539).contains(&tick);
            w.wave_rules.write().team_rules.entry(1).or_default().cheat = cheat;
            trace.write_bool(cheat).unwrap();
            for (i, &key) in keys.iter().enumerate() {
                let mode = n + i;
                let status = if mode % 3 == 1 && (270..=370).contains(&(tick % 640)) {
                    0.
                } else if mode % 5 == 2 && (101..=286).contains(&(tick % 361)) {
                    0.375
                } else {
                    1.
                };
                power.insert(key, status);
                trace.write_f(status).unwrap();
                let enabled = !(142..=179).contains(&(tick % 433));
                let boost = mode % 3 != 0 && matches!(tick % 200, 29..=116);
                trace.write_bool(enabled).unwrap();
                trace.write_bool(boost).unwrap();
                {
                    let mut tile = w.tiles.get_mut(&key).unwrap();
                    tile.enabled = enabled;
                    if boost {
                        tile.modifiers.apply_boost(1.75, 4.);
                    }
                    tile.modifiers.update(dt);
                }
                let phase = mode % 4 != 0 && (tick == 1 || tick == 1270);
                trace.write_bool(phase).unwrap();
                if phase {
                    let accepted = (0..5)
                        .filter(|_| accept_logistics_item(&w, key, FORCE.phase_item))
                        .count();
                    trace.write_i(accepted as i32).unwrap();
                }
                let id = match mode % 4 {
                    1 => 0,
                    2 => 3,
                    3 if tick % 4 == 1 => 0,
                    3 => 3,
                    _ => -1,
                };
                if id >= 0 && tick % 141 == 1 {
                    let amount = if tick == 1 { 0.005 } else { 31. };
                    trace.write_s(id).unwrap();
                    trace.write_f(amount).unwrap();
                    trace.write_f(accept_liquid(&w, key, id, amount)).unwrap();
                } else {
                    trace.write_s(-1).unwrap();
                }
            }
            let len = barrage(&w, n, tick, &mut trace);
            assert!(advance(&w, &NOOP, dt, &power));
            for j in 0..len {
                let gone = !w.projectiles.contains_key(&(1100 + j));
                trace.write_bool(gone).unwrap();
                counts[1] += usize::from(gone);
            }
            let explosion =
                matches!(tick, 1 | 2 | 39 | 57 | 120 | 405 | 849 | 1566 | 2310) || tick % 157 == 0;
            trace.write_bool(explosion).unwrap();
            if explosion {
                let team = if tick == 57 { 1 } else { 2 };
                let (x, y) = if tick <= 2 {
                    (96., 160.)
                } else {
                    (160., 160. + (tick % 123) as f32)
                };
                let damage = if tick == 405 { 570. } else { 6.375 };
                trace.write_b(team).unwrap();
                for v in [x, y, damage] {
                    trace.write_f(v).unwrap();
                }
                let blocked = absorb_explosion(&w, team, x, y, damage);
                trace.write_bool(blocked).unwrap();
                counts[2] += usize::from(blocked);
            }
            for &key in keys {
                let mut t = w.tiles.get(&key).unwrap().clone();
                counts[3] += usize::from(force_broken(&t));
                counts[4] += usize::from(t.production_progress < 0.);
                sensors(&w, key, &mut trace);
                let mut body = vec![];
                encode_dynamic_tile_sync(&mut body, &t, &power, Some(&w)).unwrap();
                trace.write_s(body.len() as i16).unwrap();
                trace.extend_from_slice(&body);
                if tick % 120 == 0 {
                    counts[5] += 1;
                    let packet = encode_block_snapshot(&w, &t, &power).unwrap().unwrap();
                    assert_eq!(&read_tcp_packet(packet.as_slice()).unwrap()[11..], body);
                    let chunk = write_msav_building_chunk_for_version(&t, 13).unwrap();
                    assert_eq!(&chunk[5..], body);
                    t = serde_json::from_slice(&serde_json::to_vec(&t).unwrap()).unwrap();
                    assert!(t.valid_building_data());
                    let restored = reload(&t, &chunk);
                    assert_eq!(force_broken(&t), force_broken(&restored));
                    assert_eq!(t.production_progress, restored.production_progress);
                    assert_eq!(radius(&t), radius(&restored));
                    assert_eq!(t.ammo_units, restored.ammo_units);
                    t.stored_liquid = restored.stored_liquid;
                    t.liquid_amount = restored.liquid_amount;
                    if tick == 1200 {
                        counts[6] += 1;
                        t = restored;
                    }
                    w.tiles.insert(key, t);
                }
            }
            let mut rng = w.game_state.extras.destruction.lock().rand.clone();
            trace.write_l(rng.next_long()).unwrap();
        }
        // Ordinary air splash has no second shield check. The shot itself
        // already had an opportunity to be intercepted before the impact.
        {
            let mut t = w.tiles.get_mut(&KEYS[0]).unwrap();
            t.transport_progress = 1.;
            set_force_broken(&mut t, false);
        }
        let id = crate::network::units::spawn_unit_world(&w, 15, 1, 96., 160., 0.).unwrap();
        let damage = 5. + n as f32;
        assert!(super::super::damage::apply_splash_damage_filtered(
            &w, &NOOP, 2, 96., 160., damage, 8., 1., -1, 0., 1., true, false, None
        ));
        trace.write_f(damage).unwrap();
        trace.write_f(w.enemies.get(&id).unwrap().health).unwrap();
        trace
            .write_f(w.tiles.get(&KEYS[0]).unwrap().production_progress)
            .unwrap();
    }
    if let Ok(dir) = std::env::var("OXIDE_FORCE_FIXTURES") {
        std::fs::write(format!("{dir}/force.bin"), trace).unwrap();
    }
    assert_eq!(counts, [38400, 4978, 183, 27064, 21090, 480, 24]);
}

#[test]
fn force_tail_rejects_truncated_or_invalid_data_before_mutation() {
    let mut t = DynamicTile {
        block: FORCE.block,
        production_progress: -0.5,
        ..Default::default()
    };
    for len in 0..17 {
        assert!(load(&mut t, &vec![0; len], 0).is_err());
    }
    let mut invalid = [0; 17];
    for i in [0, 1, 5, 9, 13] {
        invalid.fill(0);
        invalid[i..i + 4].copy_from_slice(&f32::INFINITY.to_be_bytes());
        assert!(load(&mut t, &invalid, 0).is_err());
    }
    assert!(load(&mut t, &[0; 18], 0).is_err());
    assert_eq!(t.production_progress, -0.5);
    assert!(!force_broken(&t));
}

#[test]
fn crossfire_reaches_overlapping_projectors_before_physical_bullets_move() {
    use super::super::projectiles::simulate_projectiles;
    let mut trace = vec![];
    let mut counts = [0; 5];
    for n in 0..8usize {
        let (w, _) = test_world();
        *w.game_state.core_health.write() = 0.;
        let mut power = HashMap::new();
        for (i, &key) in KEYS.iter().enumerate() {
            setup(&w, key, (i + 1) as u64);
            if (i + n) % 3 == 1 {
                assert!(accept_logistics_item(&w, key, FORCE.phase_item));
                trace.write_bool(true).unwrap();
            } else {
                trace.write_bool(false).unwrap();
            }
        }
        w.game_state.extras.destruction.lock().rand.set_seed(173);
        let mut next_id = 1000;
        for tick in 1..=720usize {
            counts[0] += 1;
            let dt = if n % 2 == 0 {
                1.
            } else {
                [0.5, 1.5, 2., 0.25][tick % 4]
            };
            trace.write_f(dt).unwrap();
            *w.game_state.simulation_time.write() += dt;
            for (i, &key) in KEYS.iter().enumerate() {
                let supply = if n == 6 {
                    0.
                } else if (n + i) % 3 == 0 && (140..=280).contains(&(tick % 360)) {
                    0.25
                } else {
                    1.
                };
                power.insert(key, supply);
                trace.write_f(supply).unwrap();
            }
            let salvo = if tick <= 620 && tick % (5 + n % 3) == 0 {
                4
            } else {
                0
            };
            trace.write_b(salvo).unwrap();
            for j in 0..salvo as usize {
                let offset = if j % 2 == 0 { 1. } else { -1. }
                    * (22 + ((n * 17 + tick * 41 + j * 11) % 118)) as f32;
                let (x, y, bearing) = match j {
                    0 => (8., 160. + offset, 0.),
                    1 => (312., 160. + offset, 180.),
                    2 => (160. + offset * 0.23, 8., 90.),
                    _ => (160. + offset * 0.23, 312., 270.),
                };
                let id = next_id;
                next_id += 1;
                let kind = [6, 14, 9, 119][(n + j + tick) % 4];
                let mut p = lightning_test_projectile(id, kind, 0.);
                p.team = if (j + tick + n) % 7 == 0 { 1 } else { 2 };
                p.damage = if n % 4 == 0 {
                    0.5
                } else {
                    bullet_stats(kind).unwrap().damage
                };
                p.source_x = x;
                p.source_y = y;
                let vel = [1., 1.25, 0.75, 0.875][(j + n) % 4];
                p.launch_motion(&w, id, bearing, vel, (0., 0.));
                assert!(p.motion.is_some());
                trace.write_i(id).unwrap();
                trace.write_s(kind).unwrap();
                trace.write_b(p.team).unwrap();
                for v in [x, y, bearing, p.damage, vel] {
                    trace.write_f(v).unwrap();
                }
                w.projectiles.insert(id, p);
                counts[1] += 1;
            }
            super::super::contacts::begin(&w);
            let before = w.projectiles.len();
            assert!(advance(&w, &NOOP, dt, &power));
            counts[2] += before - w.projectiles.len();
            trace.write_i(w.projectiles.len() as i32).unwrap();
            simulate_projectiles(&w, &NOOP, dt);
            let ids = w.game_state.extras.projectile_order.lock().clone();
            assert_eq!(ids.len(), w.projectiles.len());
            counts[3] += ids.len();
            trace.write_i(ids.len() as i32).unwrap();
            for id in ids {
                trace.write_i(id).unwrap();
                let p = w.projectiles.get(&id).unwrap();
                let m = p.motion.unwrap();
                for v in [m.x, m.y, m.vx, m.vy, m.age, p.total_ticks] {
                    trace.write_f(v).unwrap();
                }
            }
            for &key in &KEYS {
                let t = w.tiles.get(&key).unwrap();
                trace.write_bool(force_broken(&t)).unwrap();
                counts[4] += usize::from(force_broken(&t));
                for v in [t.health, t.production_progress, radius(&t)] {
                    trace.write_f(v).unwrap();
                }
            }
            let mut rng = w.game_state.extras.destruction.lock().rand.clone();
            trace.write_l(rng.next_long()).unwrap();
        }
        assert!(w.projectiles.is_empty());
    }
    if let Ok(dir) = std::env::var("OXIDE_FORCE_FIXTURES") {
        std::fs::write(format!("{dir}/crossfire.bin"), trace).unwrap();
    }
    assert_eq!(counts, [5760, 3428, 1677, 67906, 1830]);
}

#[test]
fn legacy_phase_clock_survives_the_change_to_a_typed_projector() {
    let (world, _) = test_world();
    let mut t = DynamicTile {
        block: FORCE.block,
        config: vec![1],
        team: 1,
        enabled: true,
        mass_driver_rotation: 348.,
        inventory: vec![(FORCE.phase_item, 2)],
        ..Default::default()
    };
    restore_legacy(&mut t, 600.);
    assert!(force_broken(&t));
    assert_eq!(t.config, [0]);
    assert!(t.valid_building_data());
    for (now, count) in [(601., 2), (602., 1), (951., 1), (952., 0)] {
        *world.game_state.simulation_time.write() = now;
        advance_cycle(&world, &mut t, 1., 1.);
        assert_eq!(inventory_count(&t.inventory, FORCE.phase_item), count);
        assert!(!force_broken(&t));
        t = serde_json::from_slice(&serde_json::to_vec(&t).unwrap()).unwrap();
        restore_legacy(&mut t, now);
    }
}
