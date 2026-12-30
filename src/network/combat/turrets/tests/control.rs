//! Coordinate and object control through the processor. Sample immediate
//! sensors, then let the gun turn, switch controllers and run out its timer.
use super::*;
use crate::{
    logic::{compile, ExecutorState, LAccess, LObject, LVar, SensorValue, WorldView},
    network::{
        combat::{mounts::advance_scheduled, tests::enemy_unit},
        units::{collision, test_session, StatusContainer},
    },
};

const SITE: i32 = (16 << 16) | 16;
const WALL: i32 = (26 << 16) | 21;

fn controls(view: &WorldView, mode: i16, tick: i32, dt: f32, data: &mut Vec<u8>) -> bool {
    let action = match (mode, tick) {
        (0, 2 | 10) | (1, 4) | (2, 6 | 21) => 1,       // point
        (0, 18) | (1, 1 | 11 | 77) | (2, 3 | 29) => 2, // moving unit
        (1, 38) => 3,                                  // a friendly building
        (1, 51) => 4,                                  // null
        (1, 59) => 5,                                  // number
        (1, 65) => 6,                                  // content
        (1, 26) => 8,                                  // moving bullet
        (0, 5) => 9,                                   // linked processor
        (0, 14) => 10,                                 // wrong team
        (0, 15) => 11,                                 // out of range
        (0, 7) => 7,                                   // no link or privilege
        _ => 0,
    };
    data.write_b(action).unwrap();
    if action == 0 {
        return false;
    }
    let shoot = match tick {
        4 | 10 | 21 | 59 => 0.,
        5 | 26 => 0.000002,
        6 => 0.0000001,
        38 => -0.5,
        _ => 1.,
    };
    let point = if tick == 10 {
        (7.25, 26.75)
    } else {
        (28.5, 13.625)
    };
    for value in [point.0, point.1, shoot] {
        data.write_f(value).unwrap();
    }
    let text = if matches!(action, 1 | 7 | 9..=11) {
        "control shoot gun x y request 0"
    } else {
        "control shootp gun victim request 0 0"
    };
    let mut e = ExecutorState::new(compile(text).unwrap(), vec![]);
    e.privileged = matches!(action, 1..=6 | 8);
    e.tick_delta = dt;
    let id = e.program.var_index("gun").unwrap();
    e.vars[id] = LVar::new_obj("gun", LObject::Building(SITE));
    for (name, value) in [("x", point.0), ("y", point.1), ("request", shoot)] {
        if let Some(i) = e.program.var_index(name) {
            e.vars[i] = LVar::new_num(name, f64::from(value));
        }
    }
    if let Some(i) = e.program.var_index("victim") {
        e.vars[i] = match action {
            2 => LVar::new_obj("victim", LObject::Unit(43)),
            3 => LVar::new_obj("victim", LObject::Building(WALL)),
            4 => LVar::new_obj("victim", LObject::Null),
            5 => LVar::new_num("victim", 21.),
            6 => LVar::new_obj("victim", LObject::Item(1)),
            8 => LVar::new_obj("victim", LObject::Bullet(91234)),
            _ => unreachable!(),
        };
    }
    if action >= 9 {
        let pos = if action == 11 {
            (36 << 16) | 36
        } else {
            (16 << 16) | 22
        };
        view.world.tiles.insert(
            pos,
            DynamicTile {
                position: pos,
                block: 432,
                team: if action == 10 { 2 } else { 1 },
                health: 80.,
                occupied: vec![pos],
                ..Default::default()
            },
        );
        let linked = WorldView {
            processor_pos: pos,
            ..*view
        };
        e.run_tick(Some(&linked), 1);
        view.world.tiles.remove(&pos);
    } else {
        e.run_tick(Some(view), 1);
    }
    true
}

fn sensors(view: &WorldView, data: &mut Vec<u8>) {
    let subject = LVar::new_obj("gun", LObject::Building(SITE));
    for field in [LAccess::ShootX, LAccess::ShootY, LAccess::Shooting] {
        let SensorValue::Num(value) = view.sensor(&subject, field) else {
            panic!("missing turret sensor {field:?}");
        };
        data.write_f(value as f32).unwrap();
    }
    let tile = view.world.tiles.get(&SITE).unwrap();
    let c = &tile.turret.as_ref().unwrap().control;
    data.write_f(c.logic_time.max(0.)).unwrap();
}

#[test]
fn processor_turret_control_samples_point_prediction_possession_and_expiration() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut counts = [0usize; 8];
        for a in ORDNANCE.iter().filter(|a| a.block != 374) {
            let s = turret(a.block).unwrap();
            for mode in 0..3_i16 {
                let (mut w, _) = test_world();
                w.game_state.simulation_version = version;
                w.core_position = -1;
                let (x, y) = building_world_center(SITE, a.block);
                let mut tile = DynamicTile {
                    position: SITE,
                    block: a.block,
                    team: 1,
                    health: 320.,
                    occupied: vec![SITE],
                    ..Default::default()
                };
                if s.duration > 0. {
                    tile.production_progress = s.reload;
                }
                store::ensure(&mut tile, s);
                w.tiles.insert(SITE, tile);
                w.tiles.insert(
                    WALL,
                    DynamicTile {
                        position: WALL,
                        block: 216,
                        team: 1,
                        health: 80.,
                        occupied: vec![WALL],
                        ..Default::default()
                    },
                );
                let mut enemy = enemy_unit(43);
                enemy.unit_type = 58;
                enemy.elevation = 1.;
                enemy.x = x + 46.;
                enemy.y = y + 12.;
                enemy.health = 100000.;
                StatusContainer::refresh_status_aggregate(&mut enemy);
                w.enemies.insert(43, enemy);
                collision::sample_motion(&w, 1.);
                let mut pilot = test_session(19);
                pilot.controlled_unit = ControlledUnit::Building(SITE);
                pilot.mouse_x = x - 78.;
                pilot.mouse_y = y + 54.;
                pilot.shooting = true;
                let payload = CarriedPayload::test_wall(2);
                let view = WorldView {
                    world: &w,
                    processor_pos: -1,
                    out: &NOOP,
                };
                let mut bullet =
                    crate::network::combat::tests::lightning_test_projectile(91234, 113, 210.);
                bullet.launch_motion(&w, 91234, 0., 1., (0., 0.));
                let motion = bullet.motion.as_mut().unwrap();
                motion.x = 210.;
                motion.y = 98.;
                motion.delta = (0.3, -0.48);
                let mut incoming = Some(bullet);
                w.game_state.extras.destruction.lock().rand.set_seed(1111);
                *w.game_state.simulation_time.write() = 240.;
                for value in [a.block, a.item, a.liquid, a.bullet, s.fuel, mode] {
                    data.write_s(value).unwrap();
                }
                counts[0] += 1;
                for tick in 1..=232 {
                    let dt = if mode == 0 { 0.8 } else { 1. };
                    w.game_state.simulation_time.advance(dt);
                    advance_scheduled(&w, &NOOP, dt);
                    let loaded = !matches!(tick, 4..=12|51..=60|125..=172|202..=207);
                    let active = mode == 2 && (16..=43).contains(&tick);
                    if active {
                        w.player_sessions.insert(pilot.id, pilot.clone());
                    } else {
                        w.player_sessions.remove(&pilot.id);
                    }
                    let moving = (
                        x + 46. + (tick % 57) as f32 * 0.54,
                        y + 12. - (tick % 79) as f32 * 0.28,
                    );
                    {
                        let mut foe = w.enemies.get_mut(&43).unwrap();
                        (foe.x, foe.y) = moving;
                        foe.payloads.clear();
                        if loaded {
                            foe.payloads.push(payload.clone());
                        }
                    }
                    collision::sample_motion(&w, dt);
                    let supply = mode != 1 || tick > 1;
                    if supply {
                        let mut t = w.tiles.get_mut(&SITE).unwrap();
                        if a.item >= 0 {
                            while store::insert(&mut t, a.item) {}
                        }
                        for liquid in [a.liquid, s.fuel, if s.duration > 0. { 3 } else { -1 }] {
                            if liquid >= 0 {
                                store::deliver_liquid(&mut t, s, liquid, 1000.);
                            }
                        }
                        t.turret.as_mut().unwrap().control.heat = s.heat.max(0.);
                    }
                    for value in [dt, moving.0, moving.1] {
                        data.write_f(value).unwrap();
                    }
                    for value in [loaded, active, supply] {
                        data.write_bool(value).unwrap();
                    }
                    if mode == 1 && tick == 26 {
                        w.projectiles.insert(91234, incoming.take().unwrap());
                    }
                    if controls(&view, mode, tick, dt, &mut data) {
                        counts[2] += 1;
                        sensors(&view, &mut data);
                    }
                    if mode == 1 && tick == 26 {
                        w.projectiles.remove(&91234);
                    }
                    let tile = w.tiles.get(&SITE).unwrap().clone();
                    driver::step(&w, &NOOP, tile, dt, driver::Phase::Building(1.));
                    // A player temporarily owns the gun during a logic
                    // request. Save its shared aim and the last fraction
                    // of warmup that can survive beyond the lease.
                    if mode == 2 && matches!(tick, 43 | 124) {
                        let raw = serde_json::to_vec(w.tiles.get(&SITE).unwrap().value()).unwrap();
                        let mut restored: DynamicTile = serde_json::from_slice(&raw).unwrap();
                        assert!(store::restore(&mut restored));
                        w.tiles.insert(SITE, restored);
                        crate::network::combat::checkpoint::replay::interrupt(&w);
                    }
                    sensors(&view, &mut data);
                    let tile = w.tiles.get(&SITE).unwrap();
                    let gun = tile.turret.as_ref().unwrap();
                    let c = &gun.control;
                    data.write_bool(c.target.is_some()).unwrap();
                    data.write_f(c.hold_fraction.unwrap_or_default()).unwrap();
                    for f in [gun.rotation, c.warmup, c.charge, tile.production_progress] {
                        data.write_f(f).unwrap();
                    }
                    data.write_i(c.shots).unwrap();
                    counts[1] += 1;
                    counts[3] += usize::from(active);
                    counts[4] += usize::from(c.logic_time > 0.);
                    counts[5] += usize::from(c.target.is_some());
                    counts[6] += usize::from(c.shooting);
                    if tick == 232 {
                        counts[7] += c.shots as usize;
                    }
                }
            }
        }
        // Cases, turns, instructions, player turns, active logic timers,
        // automatic targets, firing turns and total shots.
        assert_eq!(
            counts,
            [192, 44544, 1280, 1792, 30848, 22788, 28001, 4047],
            "{version:?}"
        );
        save(&format!("turret-control-{}.bin", version.name()), data);
    }
}
