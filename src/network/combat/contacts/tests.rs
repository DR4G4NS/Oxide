mod chains;
mod sleeping;
use super::super::{
    abilities, advance_destruction,
    flight_order::Group,
    force,
    projectiles::simulate_projectiles,
    tests::{insert_wall_at_team, lightning_test_projectile, test_world},
    turrets::simulate_turrets,
};
use crate::{
    compat_target::SimulationVersion,
    game::{content::block_health, turrets::turret},
    network::{
        buildings::{construction::block_footprint, turret as store},
        codec::Writes,
        outbound::NOOP,
        units::spawn_unit_world,
        world::DynamicWorld,
    },
};
use std::{collections::HashMap, sync::atomic::Ordering};

const DUO: i32 = (8 << 16) | 20;
const FORCE: i32 = (20 << 16) | 13;
const SEGMENT: i32 = (19 << 16) | 31;
const LATE: i32 = (10 << 16) | 26;
const ROUTER: i32 = (2 << 16) | 37;

fn replacements(w: &DynamicWorld, data: &mut Vec<u8>, slot: usize, tick: usize) -> usize {
    use crate::network::{
        buildings::placement::{after_placement, remove_building_from_world},
        world::next_building_generation,
    };
    let mut keys = vec![FORCE, ROUTER, DUO, SEGMENT];
    keys.rotate_left(slot % 4);
    if slot >= 4 {
        keys.reverse();
    }
    let changes = match tick {
        0 => keys,
        87 | 393 => vec![LATE],
        118 | 398 => vec![ROUTER],
        192 | 547 => vec![DUO],
        241 | 522 => vec![FORCE],
        334 | 590 => vec![SEGMENT],
        468 => vec![keys[0], keys[2]],
        _ => vec![],
    };
    data.write_b(changes.len() as u8).unwrap();
    for &key in &changes {
        let (kind, team) = match key {
            FORCE => (249, 1),
            SEGMENT => (359, 1),
            ROUTER => (266, 1),
            LATE | DUO => (349, 2),
            _ => unreachable!(),
        };
        data.write_i(key).unwrap();
        data.write_s(kind).unwrap();
        data.write_b(team).unwrap();
        remove_building_from_world(w, key);
        install(w, key, kind, team);
        w.tiles.get_mut(&key).unwrap().generation = next_building_generation();
        after_placement(w, key, &[0]);
    }
    changes.len()
}

fn aim(w: &DynamicWorld, key: i32) -> usize {
    let Some(mut t) = w.tiles.get_mut(&key) else {
        return 0;
    };
    assert_eq!(t.block, 349);
    while store::insert(&mut t, 0) {}
    t.logic_control = Some((163., 160., 1., -1));
    let c = &mut t.turret.as_mut().unwrap().control;
    c.logic_time = 120.;
    c.shots as usize
}

fn floats(data: &mut Vec<u8>, values: &[f32]) {
    for &v in values {
        data.write_f(v).unwrap();
    }
}

fn install(world: &DynamicWorld, key: i32, kind: i16, team: u8) {
    insert_wall_at_team(world, key, kind, team, block_health(kind));
    let footprint = block_footprint(world, key, kind).unwrap();
    let mut t = world.tiles.get_mut(&key).unwrap();
    t.occupied = footprint;
    // Keep all three buildings in play across both sync periods, including
    // layouts in which a reflected round returns directly to the muzzle.
    t.health = 50000.;
    if kind == 249 {
        force::set_force_broken(&mut t, true);
    }
    if let Some(s) = turret(kind) {
        store::ensure(&mut t, s);
    }
}

// The player-controlled Duo fires during the building pass. Independent
// rounds entering from the map edge already belong to the physics tree.
fn salvo(w: &DynamicWorld, data: &mut Vec<u8>, tick: usize, n: usize) -> usize {
    let count = if tick <= 630 && tick.is_multiple_of(5 + n % 3) {
        4
    } else {
        0
    };
    data.write_b(count).unwrap();
    for i in 0..count as usize {
        let id = w.next_projectile_id.fetch_add(1, Ordering::Relaxed);
        let (x, y, bearing) = match i {
            0 => (8., 46. + (tick % 17) as f32, 0.),
            1 => (312., 210. + (tick % 16) as f32, 180.),
            2 => (76. + (tick % 100) as f32, 160., 0.),
            _ => (8., 278. + (tick % 5) as f32, 0.),
        };
        let kind = [6, 14, 9, 119][(i + n + tick) % 4];
        let mut p = lightning_test_projectile(id, kind, 0.);
        p.team = if i == 1 && tick % 3 == 0 { 1 } else { 2 };
        p.damage = if (tick + n) % 4 == 0 { 88. } else { 3.5 };
        p.source_x = x;
        p.source_y = y;
        p.launch_motion(w, id, bearing, 1., (0., 0.));
        data.write_s(kind).unwrap();
        data.write_b(p.team).unwrap();
        floats(data, &[x, y, bearing, p.damage]);
        w.projectiles.insert(id, p);
    }
    count as usize
}

#[test]
fn unit_fields_share_the_physics_pass_with_projectors_and_point_defense() {
    exercise(false);
}

#[test]
fn replacing_buildings_swaps_group_slots_and_keeps_new_guns_out_of_the_previous_frame() {
    exercise(true);
}

fn exercise(replace: bool) {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut trace = vec![];
        let mut counts = [0; 9];
        for n in 0..8usize {
            let (mut w, _) = test_world();
            w.game_state.simulation_version = version;
            *w.game_state.core_health.write() = 0.;
            let scale = if n % 2 == 0 { 1. } else { 1.5 };
            w.wave_rules.write().unit_health_multiplier = scale;
            trace.write_f(scale).unwrap();
            if replace {
                counts[3] += replacements(&w, &mut trace, n, 0);
            } else {
                install(&w, FORCE, 249, 1);
                install(&w, DUO, 349, 2);
                install(&w, SEGMENT, 359, 1);
            }
            let mut ids = vec![];
            for (i, kind) in [
                if n & 2 == 0 { 7 } else { 47 },
                if n & 4 == 0 { 7 } else { 47 },
            ]
            .into_iter()
            .enumerate()
            {
                let id = spawn_unit_world(&w, kind, 1, 128., 128., 180.).unwrap();
                let mut u = w.enemies.get_mut(&id).unwrap();
                u.shield = if kind == 7 { 240. } else { 0. };
                u.health = 50000.;
                trace.write_s(kind).unwrap();
                trace.write_f(u.shield).unwrap();
                ids.push((id, i));
            }
            w.game_state.extras.destruction.lock().rand.set_seed(123);
            for tick in 1..=720 {
                if replace {
                    counts[3] += replacements(&w, &mut trace, n, tick);
                }
                counts[0] += 1;
                let dt = if n % 2 == 0 {
                    1.
                } else {
                    [0.5, 1., 0.5, 2.][tick % 4]
                };
                *w.game_state.simulation_time.write() += dt;
                let active = if n & 4 == 0 || tick % 240 < 180 {
                    1.
                } else {
                    0.
                };
                let power = HashMap::from([
                    (FORCE, active),
                    (SEGMENT, if n & 2 == 0 { active } else { 1. }),
                ]);
                floats(&mut trace, &[dt, power[&FORCE], power[&SEGMENT]]);
                for &(id, i) in &ids {
                    let mut u = w.enemies.get_mut(&id).unwrap();
                    let k = ((tick + i * 108) % 360) as i32;
                    u.x = 76. + (180 - (k - 180).abs()) as f32 * 0.5;
                    u.y = if i == 0 { 138. } else { 182. };
                    u.rotation = 180.;
                    floats(&mut trace, &[u.x, u.y, u.rotation]);
                }
                counts[1] += salvo(&w, &mut trace, tick, n);
                advance_destruction(&w, &NOOP, dt);
                let before = w.projectiles.len();
                abilities::advance(&w, &NOOP, dt);
                counts[2] += before - w.projectiles.len();
                trace.write_i(w.projectiles.len() as i32).unwrap();
                let old = aim(&w, DUO) + aim(&w, LATE);
                if replace {
                    crate::network::buildings::activity::simulate_active_buildings(
                        &w, &NOOP, dt, &power,
                    );
                    for &key in &[DUO, SEGMENT, FORCE, ROUTER, LATE] {
                        if let Some(t) = w.tiles.get(&key) {
                            let group = w.game_state.extras.buildings.lock();
                            trace
                                .write_i(group.slot(key, t.generation).unwrap() as i32)
                                .unwrap();
                        }
                    }
                } else {
                    let before = w.projectiles.len();
                    force::advance(&w, &NOOP, dt, &power);
                    counts[3] += before - w.projectiles.len();
                    trace.write_i(w.projectiles.len() as i32).unwrap();
                    simulate_turrets(&w, &NOOP, dt, &power);
                }
                let order = Group::ordered(&w, w.game_state.extras.projectile_order.lock().clone());
                let mut total = 0;
                for key in [DUO, SEGMENT, LATE] {
                    let Some(t) = w.tiles.get(&key) else {
                        assert_eq!(key, LATE);
                        continue;
                    };
                    let s = t.turret.as_ref().unwrap();
                    let c = &s.control;
                    floats(
                        &mut trace,
                        &[s.rotation, t.production_progress, c.efficiency, c.potential],
                    );
                    if key != SEGMENT {
                        trace.write_i(c.shots).unwrap();
                        total += c.shots as usize;
                    } else {
                        let lock = c
                            .threat
                            .and_then(|id| order.iter().position(|&p| p == id))
                            .map_or(-1, |v| v as i32);
                        trace.write_i(lock).unwrap();
                        counts[5] += usize::from(lock >= 0);
                        counts[6] += usize::from(c.fired);
                    }
                }
                counts[4] += total - old;
                simulate_projectiles(&w, &NOOP, dt);
                let order = w.game_state.extras.projectile_order.lock().clone();
                counts[7] += order.len();
                trace.write_i(order.len() as i32).unwrap();
                for id in order {
                    let b = w.projectiles.get(&id).unwrap();
                    trace.write_s(b.bullet_id).unwrap();
                    trace.write_b(b.team).unwrap();
                    counts[8] += usize::from(b.team == 1 && b.shooter_id > 0);
                    let m = b.motion.unwrap();
                    floats(&mut trace, &[m.x, m.y, m.vx, m.vy, m.age, b.damage]);
                }
                for &(id, _) in &ids {
                    let u = w.enemies.get(&id).unwrap();
                    floats(
                        &mut trace,
                        &[
                            u.health,
                            u.shield,
                            u.ability_data.first().copied().unwrap_or(0.),
                            u.ability_runtime.as_ref().unwrap().radius_scale,
                        ],
                    );
                }
                let t = w.tiles.get(&FORCE).unwrap();
                trace.write_bool(force::force_broken(&t)).unwrap();
                floats(&mut trace, &[t.production_progress, force::radius(&t)]);
                drop(t);
                for key in [DUO, SEGMENT, FORCE] {
                    trace.write_f(w.tiles.get(&key).unwrap().health).unwrap();
                }
                if let Some(t) = w.tiles.get(&LATE) {
                    trace.write_f(t.health).unwrap();
                }
                let mut rng = w.game_state.extras.destruction.lock().rand.clone();
                trace.write_l(rng.next_long()).unwrap();
            }
        }
        if let Some(dir) = std::env::var_os("OXIDE_MIXED_DEFENSE_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!(
                    "{}-{}.bin",
                    if replace { "replaced" } else { "mixed" },
                    version.name()
                )),
                trace,
            )
            .unwrap();
        }
        let expected = match (version, replace) {
            (SimulationVersion::Current, false) => {
                [5760, 3492, 280, 364, 288, 3704, 335, 98171, 6606]
            }
            (SimulationVersion::Previous, false) => {
                [5760, 3492, 271, 354, 288, 3704, 335, 98592, 6673]
            }
            (SimulationVersion::Current, true) => {
                [5760, 3492, 305, 128, 516, 3820, 333, 95041, 6814]
            }
            (SimulationVersion::Previous, true) => {
                [5760, 3492, 272, 128, 516, 3838, 335, 95630, 6948]
            }
        };
        assert_eq!(counts, expected, "{}", version.name());
    }
}

#[test]
fn physics_queries_keep_tied_and_retired_contacts_only_for_the_current_tick() {
    let (w, _) = test_world();
    let add = |id, x| {
        let mut p = lightning_test_projectile(id, 6, 0.);
        p.team = 2;
        p.source_x = x;
        p.source_y = 80.;
        p.damage = 11.;
        p.launch_motion(&w, id, 0., 1., (0., 0.));
        w.projectiles.insert(id, p);
    };
    add(5, 88.);
    add(7, 72.);
    super::begin(&w);
    let nearest = || super::closest(&w, 1, (80., 80.), 16.);
    assert_eq!(nearest(), Some(7));
    add(8, 80.);
    assert_eq!(nearest(), Some(7), "new round is outside this physics pass");
    assert!(super::intercept(&w, 7, true).is_some());
    assert_eq!(
        nearest(),
        Some(7),
        "the second mount can still query the old reference"
    );
    assert!(super::lookup(&w, 7).unwrap().absorbed);
    assert!(super::intercept(&w, 7, true).is_none());
    super::end(&w);
    assert!(super::lookup(&w, 7).is_none());
    super::begin(&w);
    assert_eq!(nearest(), Some(8));
}
