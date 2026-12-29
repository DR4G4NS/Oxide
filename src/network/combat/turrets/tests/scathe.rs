//! Carrier rounds, proximity fuses, impact ordnance and the next reload
//! share one clock. Resupply with the normal insertion path every tick.
use super::*;
use crate::network::combat::unit_combat::simulate_missile_units;
use crate::network::{buildings::payload_production::fresh_build, economy::payload::flight};
use std::sync::atomic::Ordering;

#[test]
fn scathe_live_ammunition_tracks_guidance_impact_fragments_and_reloads() {
    scathe(false);
    scathe(true);
}

fn scathe(moving: bool) {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut trace = vec![];
        let mut counts = [0usize; 7];
        for a in ORDNANCE.iter().filter(|a| a.block == 374) {
            for route in 0..3 {
                let (mut w, _) = test_world();
                w.game_state.simulation_version = version;
                w.core_position = (3 << 16) | 3;
                w.width = 240;
                w.height = 192;
                let cells = (w.width * w.height) as usize;
                w.floors = vec![33; cells];
                w.overlays = vec![0; cells];
                w.base_blocks = vec![0; cells];
                w.base_centers = vec![false; cells];
                let pos = (64 << 16) | 96;
                let s = turret(374).unwrap();
                let (x, y) = building_world_center(pos, s.block);
                let mut tile = DynamicTile {
                    position: pos,
                    block: s.block,
                    team: 1,
                    health: 320.,
                    generation: 10,
                    occupied: vec![pos],
                    ..Default::default()
                };
                store::ensure(&mut tile, s);
                if moving {
                    w.wave_rules.write().unit_payload_update = true;
                    let mut carrier = crate::network::combat::tests::enemy_unit(52);
                    carrier.team = 1;
                    carrier.unit_type = 24;
                    carrier.elevation = 1.;
                    carrier.health = 24000.;
                    carrier.payloads = vec![fresh_build(&w, 1, s.block).unwrap()];
                    let CarriedPayload::Build(b) = &mut carrier.payloads[0] else {
                        unreachable!()
                    };
                    b.tile.health = 320.;
                    store::ensure(&mut b.tile, s);
                    w.enemies.insert(carrier.id, carrier);
                } else {
                    w.tiles.insert(pos, tile);
                }
                let mut u = crate::network::combat::tests::enemy_unit(43);
                u.health = 100000.;
                u.shield = 9.;
                crate::network::units::StatusContainer::refresh_status_aggregate(&mut u);
                w.enemies.insert(u.id, u);
                // Match the JAR seed after creating the turret controller.
                w.game_state.extras.destruction.lock().rand.set_seed(1111);
                trace.write_s(a.item).unwrap();
                trace.write_s(a.bullet).unwrap();
                let mut shots = 0;
                for tick in 1..=2200 {
                    *w.game_state.simulation_time.write() = (240 + tick) as f32;
                    let (dx, dy) = match route {
                        0 => (175., 0.),
                        1 => (780., -256.),
                        _ => (390., ((tick + 61) % 480 - 240) as f32 * 0.45),
                    };
                    {
                        let mut u = w.enemies.get_mut(&43).unwrap();
                        u.x = x + dx;
                        u.y = y + dy;
                        u.velocity_x = 0.;
                        u.velocity_y = 0.;
                    }
                    trace.write_f(x + dx).unwrap();
                    trace.write_f(y + dy).unwrap();
                    trace
                        .write_i(w.next_enemy_id.load(Ordering::Relaxed))
                        .unwrap();
                    crate::network::combat::mounts::advance_scheduled(&w, &NOOP, 1.);
                    // A unit and a projectile may have the same numeric ID.
                    // Put an unrelated projectile in that slot for the launch.
                    let slot = w.next_enemy_id.load(Ordering::Relaxed);
                    let other =
                        crate::network::combat::tests::lightning_test_projectile(slot, 0, 0.);
                    assert!(w.projectiles.insert(slot, other).is_none());
                    let tile = if moving {
                        let carrier = {
                            let mut u = w.enemies.get_mut(&52).unwrap();
                            u.x = x + (tick % 120 - 60i32).abs() as f32 * 0.25;
                            u.y = y + (tick % 160 - 80i32).abs() as f32 * 0.5;
                            let CarriedPayload::Build(b) = &mut u.payloads[0] else {
                                unreachable!()
                            };
                            while store::insert(&mut b.tile, a.item) {}
                            u.clone()
                        };
                        trace.write_f(carrier.x).unwrap();
                        trace.write_f(carrier.y).unwrap();
                        flight::apply(&w, &NOOP, &carrier, 1.);
                        let u = w.enemies.get(&52).unwrap();
                        let CarriedPayload::Build(b) = &u.payloads[0] else {
                            unreachable!()
                        };
                        b.tile.clone()
                    } else {
                        let mut tile = w.tiles.get(&pos).unwrap().clone();
                        while store::insert(&mut tile, a.item) {}
                        driver::step(&w, &NOOP, tile, 1., driver::Phase::Building(1.));
                        w.tiles.get(&pos).unwrap().clone()
                    };
                    let (_, other) = w.projectiles.remove(&slot).unwrap();
                    assert_eq!(
                        other.target_id, -1,
                        "Scathe retargeted a different projectile"
                    );
                    simulate_missile_units(&w, &NOOP, 1.);
                    simulate_projectiles(&w, &NOOP, 1.);
                    let state = tile.turret.as_ref().unwrap();
                    let c = &state.control;
                    let (hp, shield) = {
                        let u = w.enemies.get(&43).unwrap();
                        (u.health, u.shield)
                    };
                    for v in [
                        state.rotation,
                        tile.production_progress,
                        c.warmup,
                        c.aim.0,
                        c.aim.1,
                        hp,
                        shield,
                    ] {
                        trace.write_f(v).unwrap();
                    }
                    trace.write_i(c.shots).unwrap();
                    shots = c.shots;
                    let mut missiles: Vec<_> = w
                        .enemies
                        .iter()
                        .filter(|u| u.entity_class == 39)
                        .map(|u| u.clone())
                        .collect();
                    missiles.sort_by_key(|u| u.id);
                    trace.write_s(missiles.len() as i16).unwrap();
                    for m in missiles {
                        let age = crate::game::unit_types::unit_missile_lifetime(m.unit_type)
                            .unwrap()
                            - m.missile_time;
                        trace.write_i(m.id).unwrap();
                        trace.write_s(m.unit_type).unwrap();
                        for v in [
                            m.x,
                            m.y,
                            m.rotation,
                            m.velocity_x,
                            m.velocity_y,
                            age,
                            m.health,
                        ] {
                            trace.write_f(v).unwrap();
                        }
                        counts[3] += 1;
                        if m.unit_type == 68 {
                            counts[4] += 1;
                        }
                    }
                    let order = w.game_state.extras.projectile_order.lock().clone();
                    assert_eq!(order.len(), w.projectiles.len());
                    trace.write_s(order.len() as i16).unwrap();
                    for key in order {
                        let p = w.projectiles.get(&key).unwrap();
                        let motion = p.motion.unwrap();
                        trace.write_s(p.bullet_id).unwrap();
                        for v in [motion.x, motion.y, motion.vx, motion.vy, motion.age] {
                            trace.write_f(v).unwrap();
                        }
                        counts[5] += 1;
                    }
                    trace
                        .write_l(
                            w.game_state
                                .extras
                                .destruction
                                .lock()
                                .rand
                                .clone()
                                .next_long(),
                        )
                        .unwrap();
                    if tick % 90 == 0 || tick == 1 {
                        let mut body = vec![];
                        crate::network::buildings::snapshot::encode_turret_sync(
                            &mut body,
                            &tile,
                            &std::collections::HashMap::from([(pos, 1.)]),
                            Some(&w),
                        )
                        .unwrap();
                        trace.write_i(body.len() as i32).unwrap();
                        trace.extend(body);
                        counts[6] += 1;
                    }
                    counts[1] += 1;
                }
                assert!(shots >= 2, "item={} route={route} shots={shots}", a.item);
                counts[2] += shots as usize;
                counts[0] += 1;
            }
        }
        // Lightning segments inherit the missile's motion in the new build.
        let bodies = if version == SimulationVersion::Current {
            8123
        } else {
            8334
        };
        let name = if moving {
            let air_bodies = if version == SimulationVersion::Current {
                8351
            } else {
                8492
            };
            assert_eq!(counts, [9, 19800, 24, 10872, 6701, air_bodies, 225]);
            "air-scathe"
        } else {
            assert_eq!(counts, [9, 19800, 24, 9438, 5239, bodies, 225]);
            "scathe"
        };
        save(&format!("{name}-{}.bin", version.name()), trace);
    }
}

#[test]
fn identical_launchers_keep_distinct_flights_at_the_shared_empty_tile() {
    use crate::network::{
        buildings::placement::{attach_building_to_world, detach_building_from_world},
        combat::{guidance, projectiles::spawn_launcher_unit, tests::insert_wall_at_team},
        economy::payload::EMPTY_TILE,
    };
    let (w, _) = test_world();
    let start = (184., 80.);
    let take = |pos| {
        insert_wall_at_team(&w, pos, 374, 1, 1200.);
        w.weapon_aims.insert((true, pos), start);
        let id = spawn_launcher_unit(&w, 186, 1, None, Some(pos), 128., 128., 90.).unwrap();
        let mut gun = detach_building_from_world(&w, pos).unwrap();
        gun.position = EMPTY_TILE;
        let m = w.enemies.get(&id).unwrap();
        assert_ne!(gun.generation, 0);
        assert_eq!(m.missile_source_generation, Some(gun.generation));
        assert_eq!(m.missile_source_position, Some(EMPTY_TILE));
        (gun, id)
    };
    let (a, first) = take((8 << 16) | 8);
    let (b, second) = take((8 << 16) | 22);
    assert_ne!(a.generation, b.generation);
    let read = |id| {
        let m = w.enemies.get(&id).unwrap().clone();
        guidance::intent(&w, &m).unwrap().aim
    };
    guidance::aim(&w, &a, start, (240., 72.));
    assert_eq!(read(first), (240., 72.));
    assert_eq!(read(second), start);
    let dest = (23 << 16) | 8;
    attach_building_to_world(&w, a, dest).unwrap();
    assert_eq!(read(first), (240., 72.));
    guidance::aim(&w, &b, start, (264., 120.));
    w.weapon_aims.insert((true, dest), (232., 120.));
    assert_eq!(read(second), (264., 120.));
    assert_eq!(read(first), (232., 120.));
}
