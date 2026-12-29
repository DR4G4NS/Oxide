//! A delayed shot belongs to a building instance, including the one
//! attached to a moving payload carrier. Its old coordinates are vacant.
use super::*;
use crate::network::{
    buildings::payload_production::fresh_build,
    combat::{mounts::advance_scheduled, tests::enemy_unit},
    economy::payload::flight,
    units::StatusContainer,
};

#[test]
fn turrets_in_a_moving_hold_draw_power_and_fire_from_the_carrier() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let (mut w, _) = test_world();
        w.floors.fill(33);
        w.game_state.simulation_version = version;
        w.wave_rules.write().unit_payload_update = true;
        let mut bytes = Vec::new();
        let mut shots = 0;
        let mut resumed = 0;
        for a in ORDNANCE.iter().filter(|a| a.block != 374) {
            let s = turret(a.block).unwrap();
            w.enemies.clear();
            w.projectiles.clear();
            w.puddles.clear();
            w.game_state.extras.rounds.lock().clear();
            w.game_state.extras.projectile_order.lock().clear();
            let mut target = enemy_unit(43);
            if !s.ground {
                target.unit_type = 15;
                target.elevation = 1.;
            }
            target.x = 182.;
            target.y = 120.;
            target.health = 100000.;
            target.shield = 9.;
            StatusContainer::refresh_status_aggregate(&mut target);
            w.enemies.insert(target.id, target);
            let mut carrier = enemy_unit(52);
            carrier.team = 1;
            carrier.unit_type = 24;
            carrier.health = 24000.;
            carrier.elevation = 1.;
            carrier.payloads = vec![
                fresh_build(&w, 1, s.block).unwrap(),
                fresh_build(&w, 1, 410).unwrap(),
            ];
            let CarriedPayload::Build(b) = &mut carrier.payloads[0] else {
                unreachable!()
            };
            store::ensure(&mut b.tile, s);
            w.enemies.insert(carrier.id, carrier);
            w.game_state.extras.destruction.lock().rand.set_seed(1111);
            w.game_state.extras.destruction.lock().next_lightning = 0;
            for id in [s.block, a.item, a.liquid, a.bullet, s.fuel] {
                bytes.write_s(id).unwrap();
            }
            let mut interrupted = false;
            for tick in 1..=256 {
                *w.game_state.simulation_time.write() = (240 + tick) as f32;
                advance_scheduled(&w, &NOOP, 1.);
                let carrier = {
                    let mut u = w.enemies.get_mut(&52).unwrap();
                    u.x = 96. + (tick % 120 - 60i32).abs() as f32 * 0.5;
                    u.y = 100. + (tick % 64 - 32i32).abs() as f32;
                    let CarriedPayload::Build(b) = &mut u.payloads[0] else {
                        unreachable!()
                    };
                    let t = &mut b.tile;
                    if a.item >= 0 {
                        while store::insert(t, a.item) {}
                    }
                    for l in [a.liquid, s.fuel, if s.duration > 0. { 3 } else { -1 }] {
                        if l >= 0 {
                            store::deliver_liquid(t, s, l, 1000.);
                        }
                    }
                    u.clone()
                };
                bytes.write_f(carrier.x).unwrap();
                bytes.write_f(carrier.y).unwrap();
                flight::apply(&w, &NOOP, &carrier, 1.);
                simulate_projectiles(&w, &NOOP, 1.);
                let (hp, shield) = {
                    let u = w.enemies.get(&43).unwrap();
                    (u.health, u.shield)
                };
                let u = w.enemies.get(&52).unwrap();
                let CarriedPayload::Build(b) = &u.payloads[0] else {
                    unreachable!()
                };
                let t = &b.tile;
                let state = t.turret.as_ref().unwrap();
                let c = &state.control;
                bytes.write_bool(c.target.is_some()).unwrap();
                for f in [
                    state.rotation,
                    t.production_progress,
                    c.warmup,
                    c.efficiency,
                    c.potential,
                    c.aim.0,
                    c.aim.1,
                    hp,
                    shield,
                ] {
                    bytes.write_f(f).unwrap();
                }
                bytes.write_i(c.shots).unwrap();
                bytes.write_i(c.pending as i32).unwrap();
                if tick == 256 {
                    shots += c.shots;
                }
                let reload = !interrupted && c.pending > 0;
                drop(u);
                bytes.write_i(w.projectiles.len() as i32).unwrap();
                if reload {
                    crate::network::combat::checkpoint::replay::reload_body(&w, 52);
                    crate::network::combat::checkpoint::replay::interrupt(&w);
                    interrupted = true;
                    resumed += 1;
                }
            }
        }
        eprintln!("air guns {version:?} {shots} shots {resumed} reloads");
        assert_eq!((shots, resumed), (2507, 12));
        save(&format!("turret-flight-{}.bin", version.name()), bytes);
    }
}

#[test]
fn pickup_and_drop_preserve_separate_delays_for_identical_turrets() {
    use crate::{
        network::{
            buildings::{
                placement::{
                    after_placement, attach_building_to_world, detach_building_from_world,
                },
                snapshot::build_payload_version,
            },
            combat::{checkpoint::replay, tests::insert_wall_at_team},
        },
        state::weapons::{ScheduledBarrel, ScheduledShot},
    };
    let (w, _) = test_world();
    let ammo = &ORDNANCE[3];
    let s = turret(ammo.block).unwrap();
    let barrel = s.volley(0)[1];
    let mut u = enemy_unit(63);
    u.team = 1;
    u.unit_type = 24;
    u.x = 96.;
    u.y = 112.;
    let mut ids = vec![];
    for pos in [(7 << 16) | 12, (8 << 16) | 20] {
        insert_wall_at_team(&w, pos, s.block, 1, 320.);
        after_placement(&w, pos, &[0]);
        {
            let mut t = w.tiles.get_mut(&pos).unwrap();
            t.generation = 0;
            let c = &mut store::ensure(&mut t, s).control;
            c.pending = 1;
            c.aim = (160., 160.);
        }
        w.game_state
            .extras
            .rounds
            .lock()
            .push(ScheduledShot::Turret(ScheduledBarrel {
                position: pos,
                generation: 0,
                ammo,
                barrel,
            }));
        let t = detach_building_from_world(&w, pos).unwrap();
        ids.push(t.generation);
        u.payloads.push(CarriedPayload::Build(CarriedBuildPayload {
            tile: t,
            version: build_payload_version(s.block),
            sync: vec![],
        }));
        // Even an identical replacement must not receive the old callback.
        insert_wall_at_team(&w, pos, s.block, 1, 320.);
    }
    assert!(ids.iter().all(|&id| id != 0));
    assert_ne!(ids[0], ids[1]);
    u.payloads.reverse();
    w.enemies.insert(u.id, u);
    advance_scheduled(&w, &NOOP, 4.);
    replay::reload_body(&w, 63);
    replay::interrupt(&w);
    let CarriedPayload::Build(dropped) = w.enemies.get_mut(&63).unwrap().payloads.pop().unwrap()
    else {
        unreachable!()
    };
    let dest = (22 << 16) | 19;
    attach_building_to_world(&w, dropped.tile, dest).unwrap();
    advance_scheduled(&w, &NOOP, 1.);
    assert!(w.game_state.extras.rounds.lock().is_empty());
    assert_eq!(w.projectiles.len(), 2);
    let read = |t: &DynamicTile| {
        let c = &t.turret.as_ref().unwrap().control;
        (t.generation, c.shots, c.pending)
    };
    assert_eq!(read(&w.tiles.get(&dest).unwrap()), (ids[0], 1, 0));
    let u = w.enemies.get(&63).unwrap();
    let CarriedPayload::Build(b) = &u.payloads[0] else {
        unreachable!()
    };
    assert_eq!(read(&b.tile), (ids[1], 1, 0));
}
