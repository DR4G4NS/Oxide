//! Orders and mobilization decisions as observed before CommandAI.updateUnit.
use super::{authority_tests::authority_world, wave_tests::place, *};
use crate::network::{buildings::turret, codec::Writes, combat::rts};

const WIDTH: i32 = 160;
const HEIGHT: i32 = 128;
const HOME: i32 = (12 << 16) | 28;
const FRONT: i32 = (42 << 16) | 30;
const POWER: i32 = (86 << 16) | 30;
const FOE: i32 = (130 << 16) | 63;

fn write_scenario(mode: i32, team: u8, seed: i32, data: &mut Vec<u8>) -> (usize, usize) {
    let mut w = authority_world();
    w.width = WIDTH;
    w.height = HEIGHT;
    let len = (WIDTH * HEIGHT) as usize;
    let floor = if mode == 9 { 22 } else { 33 };
    w.floors = vec![floor; len];
    w.base_blocks = vec![0; len];
    w.base_centers = vec![false; len];
    w.overlays = vec![0; len];
    w.core_position = FOE;
    let reinforcement = mode == 24 || mode == 25;
    let ticks = if reinforcement { 1536 } else { 120 };
    let minimum = if mode == 22 { 2 } else { 4 };
    let maximum = if mode == 17 { 4 } else { 50 };
    let min_weight = if mode == 27 { 400. } else { 1.2 };
    let spawn = mode != 25;
    {
        let mut rules = w.wave_rules.write();
        rules.waves_enabled = true;
        rules.unit_cap = 1000;
        rules.team_rules.insert(
            team,
            TeamRule {
                rts_ai: true,
                rts_min_squad: minimum,
                rts_max_squad: maximum,
                rts_min_weight: min_weight,
                ai_core_spawn: spawn,
                ..Default::default()
            },
        );
    }
    data.write_i(mode).unwrap();
    data.write_b(team).unwrap();
    data.write_i(seed).unwrap();
    data.write_s(floor).unwrap();
    data.write_i(ticks).unwrap();
    data.write_i(minimum).unwrap();
    data.write_i(maximum).unwrap();
    data.write_f(min_weight).unwrap();
    data.write_bool(spawn).unwrap();

    let mut sites = vec![
        (HOME, 339, team),
        (FOE, 339, 1),
        (FRONT, 216, team),
        (POWER, 308, 1),
    ];
    if matches!(mode, 4 | 9 | 19 | 21 | 23) {
        sites.extend([
            ((81 << 16) | 90, 306, 1),
            ((114 << 16) | 64, 325, 1),
            ((96 << 16) | 105, 181, 1),
        ]);
    }
    if matches!(mode, 12 | 18 | 27) {
        sites.push(((55 << 16) | 30, 349, 1));
    }
    if mode == 13 {
        sites.push(((49 << 16) | 31, 216, team));
    }
    if mode == 20 {
        for i in 0..27 {
            sites.push((((64 + i * 3) << 16) | (44 + i), 308, 1));
        }
    }
    if reinforcement {
        sites.push(((12 << 16) | 90, 340, team));
    }
    data.write_i(sites.len() as i32).unwrap();
    for (pos, block, owner) in sites {
        place(&w, pos, block, owner);
        data.write_i(pos).unwrap();
        data.write_s(block).unwrap();
        data.write_b(owner).unwrap();
        let loaded = block == 349 && mode != 12;
        data.write_bool(loaded).unwrap();
        if loaded {
            let mut t = w.tiles.get_mut(&pos).unwrap();
            for _ in 0..8 {
                assert!(turret::insert(&mut t, 0));
            }
            t.turret.as_mut().unwrap().control.potential = 1.;
        }
    }
    let count = match mode {
        1 => 3,
        2 => 5,
        4 | 6 | 23 => 8,
        10..=14 | 22 => 2,
        24 | 25 => 0,
        _ => 4,
    };
    let mut roster = Vec::new();
    for i in 0..count {
        let kind = match mode {
            8 => 15,
            9 => 25,
            23 if i >= 4 => 25,
            26 => 40,
            _ => 0,
        };
        let flag = if mode == 7 || mode == 16 || mode == 6 && i % 2 == 1 {
            9.
        } else {
            0.
        };
        let (x, y) = if mode == 5 {
            (195. + i as f32 * 37., 252.)
        } else {
            (
                195. + (i % 2) as f32 * 17.,
                245. + ((i % 4) / 2) as f32 * 17.
                    + if i >= 4 && mode != 2 && mode != 6 {
                        525.
                    } else {
                        0.
                    },
            )
        };
        roster.push((team, kind, x, y, flag, (mode == 2 || mode == 3) && i == 0));
    }
    match mode {
        10 => roster.push((1, 0, 443., 275., 0., false)),
        11 => roster.push((1, 0, 286., 225., 0., false)),
        13 => roster.push((1, 15, 392., 248., 0., false)),
        15..=17 | 19 => roster.push((1, 4, 450., 261., 0., false)),
        _ => {}
    }
    data.write_i(roster.len() as i32).unwrap();
    let mut ids = vec![];
    for (owner, kind, x, y, flag, busy) in roster {
        let id = spawn_unit_world(&w, kind, owner, x, y, 0.).unwrap();
        w.enemies.get_mut(&id).unwrap().flag = flag;
        if owner == team {
            ids.push(id);
            if busy {
                let mut o = fresh_command_order(id, 0);
                o.target_x = Some(780.);
                o.target_y = Some(516.);
                w.unit_orders.insert(id, o);
            }
            if mode == 21 && ids.len() == 1 {
                w.strategy
                    .units
                    .entry(id)
                    .or_default()
                    .unreachable
                    .insert(POWER);
            }
        }
        data.write_i(id).unwrap();
        data.write_b(owner).unwrap();
        data.write_s(kind).unwrap();
        data.write_f(x).unwrap();
        data.write_f(y).unwrap();
        data.write_d(flag).unwrap();
        data.write_bool(busy).unwrap();
    }
    let hits: Vec<_> = match mode {
        10 | 12 | 13 | 14 => vec![FRONT],
        11 => vec![FRONT, HOME],
        _ => vec![],
    };
    data.write_i(hits.len() as i32).unwrap();
    for &p in &hits {
        data.write_i(p).unwrap();
    }
    w.game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(seed as i64);
    *w.game_state.simulation_time.write() = 41.25;
    crate::network::simulation::teams::update(&w, &crate::network::outbound::NOOP);
    for p in hits {
        let block = w.tiles.get(&p).unwrap().block;
        rts::attacked(&w, team, p, block);
    }
    if !ids.is_empty() {
        for p in [(688., 240.), (872., 553.), (729., 890.)] {
            data.write_f(rts::estimate(&w, team, &ids, p)).unwrap();
        }
    }
    let mut visits = 0;
    for frame in 1..=ticks {
        let now = 41.25 + frame as f32;
        *w.game_state.simulation_time.write() = now;
        crate::network::simulation::teams::update(&w, &crate::network::outbound::NOOP);
        let state = w.strategy.commanders.get(&team).unwrap();
        if state.last_update == now {
            visits += 1;
        }
        data.write_f(state.last_update).unwrap();
        data.write_f(state.last_spawn).unwrap();
        drop(state);
        data.write_i(w.enemies.len() as i32).unwrap();
    }
    let emitted = w.active_unit_ids();
    data.write_i(emitted.len() as i32).unwrap();
    let mut orders = 0;
    for id in emitted {
        let u = w.enemies.get(&id).unwrap().clone();
        data.write_s(u.unit_type).unwrap();
        data.write_b(u.team).unwrap();
        data.write_f(u.x).unwrap();
        data.write_f(u.y).unwrap();
        data.write_d(u.flag).unwrap();
        let o = w
            .unit_orders
            .get(&id)
            .map(|entry| entry.clone())
            .unwrap_or_default();
        if o.target_kind != 0 || o.target_x.is_some() {
            orders += 1;
        }
        data.write_b(o.target_kind).unwrap();
        data.write_i(o.target_id).unwrap();
        data.write_f(o.target_x.unwrap_or(-1.)).unwrap();
        data.write_f(o.target_y.unwrap_or(-1.)).unwrap();
    }
    data.write_f(w.game_state.extras.destruction.lock().rand.next_float())
        .unwrap();
    if mode == 24 {
        assert_eq!(w.enemies.len(), 2);
    }
    if mode == 25 {
        assert!(w.enemies.is_empty());
    }
    if mode == 0 || mode == 16 || mode == 17 {
        assert_eq!(orders, 4);
    }
    if mode == 1 || mode == 14 || mode == 15 {
        assert_eq!(orders, 0);
    }
    (orders, visits)
}

#[test]
fn squad_controller_priorities_defense_mobilization_and_core_clocks() {
    let mut data = Vec::new();
    let (mut cases, mut orders, mut visits) = (0, 0, 0);
    for team in [2, 4] {
        for mode in 0..28 {
            for seed in [312, 701, 10333, 88729] {
                let (n, t) = write_scenario(mode, team, seed, &mut data);
                cases += 1;
                visits += t;
                orders += n;
            }
        }
    }
    assert_eq!((cases, visits, orders), (224, 416, 672));
    if let Some(dir) = std::env::var_os("OXIDE_SQUAD_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("squads.bin"), data).unwrap();
    }
}

#[test]
fn squad_orders_drive_actual_command_ai_until_engagement_or_abandonment() {
    use crate::{game::unit_types::unit_stats, network::outbound::NOOP};
    let mut data = vec![];
    let (mut routes, mut frames, mut moving) = (0, 0, 0);
    for kind in [0, 1, 3, 15, 17, 38, 40, 44, 52] {
        for mode in 0..6 {
            let mut w = authority_world();
            w.width = WIDTH;
            w.height = HEIGHT;
            let len = (WIDTH * HEIGHT) as usize;
            w.floors = vec![33; len];
            w.base_blocks = vec![0; len];
            w.base_centers = vec![false; len];
            w.overlays = vec![0; len];
            w.core_position = FOE;
            {
                let mut rules = w.wave_rules.write();
                rules.waves_enabled = true;
                rules.unit_cap = 1000;
                rules.team_rules.insert(
                    2,
                    TeamRule {
                        rts_ai: true,
                        rts_min_squad: 1,
                        rts_max_squad: 1,
                        ai_core_spawn: false,
                        ..Default::default()
                    },
                );
            }
            let position = (72 << 16) | 56;
            let nearest = (88 << 16) | 59;
            let mut sites = vec![
                (HOME, 339, 2),
                (FOE, 339, 1),
                (position, 216, 2),
                (nearest, 308, 1),
            ];
            if mode == 2 {
                sites.push(((78 << 16) | 56, 216, 2));
            }
            if mode == 3 {
                sites.push(((80 << 16) | 56, 349, 1));
            }
            if mode == 4 {
                for x in 86..=91 {
                    for y in 57..=62 {
                        if x == 86 || y == 57 || x == 91 || y == 62 {
                            sites.push(((x << 16) | y, 216, 2));
                        }
                    }
                }
            }
            if mode == 5 {
                for y in 0..HEIGHT {
                    sites.push(((58 << 16) | y, 216, 2));
                }
            }
            data.write_i(mode).unwrap();
            data.write_s(kind).unwrap();
            data.write_i(sites.len() as i32).unwrap();
            for (p, b, team) in sites {
                place(&w, p, b, team);
                data.write_i(p).unwrap();
                data.write_s(b).unwrap();
                data.write_b(team).unwrap();
            }
            let id = spawn_unit_world(&w, kind, 2, 248., 425., 137.).unwrap();
            data.write_i(id).unwrap();
            let mut order = fresh_command_order(id, 0);
            order.stances = 1 << 1;
            w.unit_orders.insert(id, order);
            if mode == 1 || mode == 2 {
                let (target, x, y) = if mode == 1 {
                    (0, 613., 413.)
                } else {
                    (15, 624., 448.)
                };
                let enemy = spawn_unit_world(&w, target, 1, x, y, 0.).unwrap();
                data.write_i(enemy).unwrap();
                data.write_s(target).unwrap();
                data.write_f(x).unwrap();
                data.write_f(y).unwrap();
            }
            *w.game_state.simulation_time.write() = 1000.;
            w.game_state.extras.destruction.lock().rand.set_seed(7000);
            crate::network::simulation::teams::update(&w, &crate::network::outbound::NOOP);
            if (1..=3).contains(&mode) {
                rts::attacked(&w, 2, position, 216);
            }
            for tick in 1..=660 {
                w.game_state.world_ticks.store(tick, Ordering::Relaxed);
                *w.game_state.simulation_time.write() = 1120. + tick as f32;
                collision::sample_motion(&w, 1.);
                crate::network::simulation::teams::update(&w, &crate::network::outbound::NOOP);
                let snap = w.enemies.get(&id).unwrap().clone();
                unit_orders::drive_order(&w, &NOOP, &snap, 1.);
                if unit_stats(kind).unwrap().can_boost {
                    crate::network::simulation::units::finish_elevation(&w, 1.);
                }
                let u = w.enemies.get(&id).unwrap().clone();
                let o = w.unit_orders.get(&id).unwrap().clone();
                data.write_b(o.target_kind).unwrap();
                data.write_i(o.target_id).unwrap();
                data.write_i(
                    w.strategy
                        .units
                        .get(&id)
                        .map_or(0, |m| m.unreachable.len() as i32),
                )
                .unwrap();
                for f in [
                    u.x,
                    u.y,
                    u.velocity_x,
                    u.velocity_y,
                    u.rotation,
                    u.elevation,
                    o.target_x.unwrap_or(-1.),
                    o.target_y.unwrap_or(-1.),
                ] {
                    data.write_f(f).unwrap();
                }
                if u.velocity_x.abs() + u.velocity_y.abs() > 0.0001 {
                    moving += 1;
                }
                frames += 1;
            }
            routes += 1;
        }
    }
    assert_eq!((routes, frames, moving), (54, 35_640, 26_964));
    if let Some(dir) = std::env::var_os("OXIDE_SQUAD_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("squad-flight.bin"), data).unwrap();
    }
}
