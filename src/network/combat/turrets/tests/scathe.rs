//! Carrier rounds, proximity fuses, impact ordnance and the next reload
//! share one clock. Resupply with the normal insertion path every tick.
use super::*;
use crate::network::combat::unit_combat::simulate_missile_units;
use std::sync::atomic::Ordering;

#[test]
fn scathe_live_ammunition_tracks_guidance_impact_fragments_and_reloads() {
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
                w.game_state.extras.destruction.lock().rand.set_seed(1111);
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
                w.tiles.insert(pos, tile);
                let mut u = crate::network::combat::tests::enemy_unit(43);
                u.health = 100000.;
                u.shield = 9.;
                crate::network::units::StatusContainer::refresh_status_aggregate(&mut u);
                w.enemies.insert(u.id, u);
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
                    let mut tile = w.tiles.get(&pos).unwrap().clone();
                    while store::insert(&mut tile, a.item) {}
                    driver::step(&w, &NOOP, tile, 1., driver::Phase::Building(1.));
                    simulate_missile_units(&w, &NOOP, 1.);
                    simulate_projectiles(&w, &NOOP, 1.);
                    let tile = w.tiles.get(&pos).unwrap().clone();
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
        assert_eq!(counts, [9, 19800, 24, 9438, 5239, bodies, 225]);
        save(&format!("scathe-{}.bin", version.name()), trace);
    }
}
