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
        units::{collision::sample_motion, fresh_command_order, spawn_unit_world, StatusContainer},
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

#[derive(Clone, Copy, PartialEq)]
enum Engagement {
    Hold,
    ReturnFire,
    Siege,
    Battery,
    Escort,
    VariableEscort,
}

fn trace(
    data: &mut Vec<u8>,
    version: SimulationVersion,
    layout: usize,
    mode: Engagement,
    counts: &mut [usize; 12],
) -> usize {
    let attack = mode != Engagement::Hold;
    let battery = mode == Engagement::Battery;
    let siege = mode == Engagement::Siege || battery;
    // The three gun slots mix direct fire, arcing shells and bursts.
    let loads = if battery {
        [[0, 8, 20], [9, 20, 1], [21, 8, 0], [0, 22, 9]][layout]
    } else {
        [0; 3]
    };
    let blocks = loads.map(|n| ORDNANCE[n].block);
    let variable = mode == Engagement::VariableEscort;
    let escort = variable || mode == Engagement::Escort;
    let convoy = [
        27, 31, 5, 0, 3, 21, 5, 31, 27, 6, 0, 24, 31, 1, 6, 20, 27, 1, 21, 3, 5, 0,
    ];
    let n = if escort { convoy.len() } else { N };
    let guns = if siege && layout >= 2 {
        [(46 << 16) | 39, (54 << 16) | 42, (62 << 16) | 45]
    } else {
        GUNS
    };
    let hp = blocks.map(|block| match mode {
        Engagement::Hold => 320.,
        Engagement::ReturnFire | Engagement::Escort | Engagement::VariableEscort => 50_000.,
        Engagement::Siege | Engagement::Battery => crate::game::content::block_health(block),
    });
    let mut destroyed = [false; 3];
    let mut shots = [0; 3];
    let mut previous = vec![None; n];
    let mut switches = 0;
    let (mut w, _) = test_world();
    w.game_state.simulation_version = version;
    w.width = 112;
    w.height = 112;
    w.floors = vec![if escort { 26 } else { 33 }; 112 * 112];
    w.overlays = vec![0; 112 * 112];
    w.base_blocks = vec![0; 112 * 112];
    w.base_centers = vec![false; 112 * 112];
    w.sharded_unit_cap = 1000;
    let power = HashMap::new();
    for (i, pos) in guns.into_iter().enumerate() {
        let block = blocks[i];
        insert_wall_at_team(&w, pos, block, 2, hp[i]);
        if battery {
            let area =
                crate::network::buildings::construction::block_footprint(&w, pos, block).unwrap();
            let mut tile = w.tiles.get_mut(&pos).unwrap();
            tile.occupied = area;
            drop(tile);
            data.write_s(block).unwrap();
            data.write_s(ORDNANCE[loads[i]].item).unwrap();
        }
        after_placement(&w, pos, &[0]);
        data.write_i(pos).unwrap();
    }
    let mut ids = Vec::new();
    for i in 0..n {
        let stride = if escort { [1, 21, 7, 9] } else { [1, 11, 5, 7] };
        let j = (i * stride[layout] + layout * 5) % n;
        let kind = if escort {
            convoy[j]
        } else {
            [0, 5, 3, 1, 6, 5, 1, 3, 5, 0, 6, 1][j]
        };
        let x = 185. + ((j * 31 + 13 * layout) % 63) as f32;
        let y = if escort {
            188. + (j / 11) as f32 * 320. + (j % 11) as f32 * 17.
        } else {
            268. + (j / 4) as f32 * 120. + (j % 4) as f32 * 24.
        };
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
        if escort {
            data.write_s(
                crate::game::abilities::fields(kind)
                    .first()
                    .map_or(-1, |s| i16::from(s.slot)),
            )
            .unwrap();
        }
        ids.push(id);
    }
    crate::network::buildings::construction::index_world(&mut w);
    w.game_state.extras.destruction.lock().rand.set_seed(1123);
    let mut elapsed = 1000f64;
    // A short cycle with a slow frame followed by catch-up frames.
    // It runs for the same total duration as the fixed-step scenario.
    let steps = [
        0.25, 1.75, 0.5, 1.5, 0.75, 1.25, 0.5, 1.5, 2.25, 0.5, 0.25, 1.0,
    ];
    for tick in 1..=TICKS {
        let dt = if variable {
            steps[(tick - 1 + layout * 3) % steps.len()]
        } else {
            1.0f32
        };
        if variable {
            data.write_f(dt).unwrap();
        }
        elapsed += f64::from(dt);
        *w.game_state.simulation_time.write() = elapsed as f32;
        w.game_state
            .world_ticks
            .store(tick as u64, Ordering::Relaxed);
        sample_motion(&w, dt);
        crate::network::combat::mounts::advance_scheduled(&w, &NOOP, dt);
        crate::network::combat::begin_unit_frame(&w, &NOOP, dt);
        let before: Vec<_> = ids
            .iter()
            .map(|id| {
                w.enemies
                    .get(id)
                    .map(|u| (u.health, u.shield, u.x))
                    .unwrap_or_default()
            })
            .collect();
        simulate_all_unit_statuses(&w, &NOOP, dt);
        simulate_allied_units(&w, &NOOP, dt);
        abilities::after_statuses(&w, &NOOP, dt);
        if escort {
            crate::network::simulation::simulate_enemy_point_defense(&w, &NOOP, dt);
        }
        for (i, pos) in guns.into_iter().enumerate() {
            if let Some(mut t) = w.tiles.get_mut(&pos).filter(|t| t.block == blocks[i]) {
                while store::insert(&mut t, ORDNANCE[loads[i]].item) {}
            }
        }
        simulate_active_buildings(&w, &NOOP, dt, &power);
        if siege {
            for (i, pos) in guns.iter().enumerate() {
                if let Some(t) = w.tiles.get(pos).filter(|t| t.block == blocks[i]) {
                    shots[i] = t.turret.as_ref().unwrap().control.shots;
                }
            }
        }
        simulate_projectiles(&w, &NOOP, dt);
        for (index, (&id, (hp, shield, x))) in ids.iter().zip(before).enumerate() {
            let unit = w.enemies.get(&id);
            if battery {
                data.write_bool(unit.is_some()).unwrap();
                if unit.is_none() {
                    continue;
                }
            }
            let u = unit.unwrap_or_else(|| panic!("unit {id} died on tick {tick}"));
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
            if escort {
                let state = u.status_aggregate();
                let over = u
                    .statuses
                    .iter()
                    .find(|e| e.effect == 14)
                    .map_or(0., |e| e.time);
                floats(data, &[over, state.speed, state.reload, state.damage]);
                if let Some(field) = crate::game::abilities::fields(u.unit_type).first() {
                    let clock = u.ability_runtime.as_ref().unwrap();
                    data.write_f(clock.timer).unwrap();
                    if field.kind == crate::game::abilities::REPAIR {
                        floats(data, &clock.repair_clocks());
                    }
                }
            }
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
                    let target = match m.lock.map(|l| l.hit) {
                        Some(ProjectileHit::Building(p)) => p,
                        _ => -1,
                    };
                    if siege && cmd.shoot {
                        if let Some(gun) = guns.iter().position(|&p| p == target) {
                            if previous[index].is_some_and(|old| old != gun && destroyed[old]) {
                                switches += 1;
                            }
                            previous[index] = Some(gun);
                        }
                    }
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
                    if siege {
                        data.write_i(target).unwrap();
                    }
                    counts[7] += 1;
                    counts[8] += usize::from(cmd.shoot);
                    if tick == TICKS {
                        counts[9] += m.shots as usize;
                    }
                }
            }
        }
        for (i, pos) in guns.into_iter().enumerate() {
            let tile = w
                .tiles
                .get(&pos)
                .filter(|t| t.block == blocks[i])
                .map(|t| t.clone());
            if siege {
                data.write_bool(tile.is_some()).unwrap();
                if tile.is_none() {
                    if !destroyed[i] {
                        counts[5] += shots[i] as usize;
                        data.write_i(shots[i]).unwrap();
                        destroyed[i] = true;
                    }
                    continue;
                }
            }
            let t = tile.unwrap();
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
                counts[10] += usize::from(t.health < hp[i]);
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
    if siege {
        assert!(
            destroyed.into_iter().all(|b| b),
            "layout {layout} live {destroyed:?}"
        );
    }
    switches
}

#[test]
fn marching_squads_keep_formation_and_field_pulses_under_turret_fire() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut counts = [0; 12];
        for layout in 0..4 {
            trace(&mut data, version, layout, Engagement::Hold, &mut counts);
        }
        assert_eq!(
            counts,
            [34560, 179, 238, 375, 34512, 409, 96, 0, 0, 0, 0, 0],
            "{}",
            version.name()
        );
        let mut firing = [0; 12];
        for layout in 0..4 {
            trace(
                &mut data,
                version,
                layout,
                Engagement::ReturnFire,
                &mut firing,
            );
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
        let mut siege = [0; 12];
        let mut switches = 0;
        for layout in 0..4 {
            switches += trace(&mut data, version, layout, Engagement::Siege, &mut siege);
        }
        assert_eq!(switches, 16, "{}", version.name());
        assert_eq!(
            siege,
            [34560, 163, 219, 42, 34508, 46, 12, 92160, 8413, 254, 497, 19128],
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

#[test]
fn mixed_turrets_defend_against_a_moving_squad_and_retarget_after_losses() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut counts = [0; 12];
        let mut switches = 0;
        for layout in 0..4 {
            switches += trace(&mut data, version, layout, Engagement::Battery, &mut counts);
        }
        let (expected, changes) = match version {
            SimulationVersion::Current => (
                [
                    32824, 143, 218, 65, 32770, 74, 14, 88688, 8574, 250, 566, 17858,
                ],
                16,
            ),
            SimulationVersion::Previous => (
                [
                    32824, 143, 218, 66, 32770, 75, 15, 88688, 8974, 267, 598, 19388,
                ],
                17,
            ),
        };
        assert_eq!(counts, expected, "{}", version.name());
        assert_eq!(switches, changes, "{}", version.name());
        if let Some(dir) = std::env::var_os("OXIDE_BATTERY_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("battery-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}

#[test]
fn escort_fields_and_naval_fire_follow_a_single_move_order() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut counts = [0; 12];
        for layout in 0..4 {
            trace(&mut data, version, layout, Engagement::Escort, &mut counts);
        }
        let (hits, triggered, damage, projectiles) = match version {
            SimulationVersion::Current => (271, 81598, 7001, 113398),
            SimulationVersion::Previous => (270, 81599, 7000, 113624),
        };
        assert_eq!(
            counts,
            [
                63360,
                198,
                3152,
                hits,
                62998,
                418,
                96,
                155520,
                triggered,
                2661,
                damage,
                projectiles
            ],
            "{}",
            version.name()
        );
        if let Some(dir) = std::env::var_os("OXIDE_CONVOY_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("convoy-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}

#[test]
fn naval_escorts_match_under_variable_steps_and_repeated_short_frames() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut counts = [0; 12];
        for layout in 0..4 {
            trace(
                &mut data,
                version,
                layout,
                Engagement::VariableEscort,
                &mut counts,
            );
        }
        let expected = match version {
            SimulationVersion::Current => [
                63360, 198, 3155, 258, 62893, 415, 96, 155520, 81472, 2589, 6990, 115147,
            ],
            SimulationVersion::Previous => [
                63360, 198, 3156, 262, 62893, 415, 96, 155520, 81470, 2589, 6993, 114797,
            ],
        };
        assert_eq!(counts, expected, "{}", version.name());
        if let Some(dir) = std::env::var_os("OXIDE_VARIABLE_ESCORT_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("escort-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}

#[test]
fn retired_wall_neighbors_keep_their_penalty_until_repacked() {
    use crate::network::buildings::placement::remove_building_from_world;
    use crate::network::combat::enemy::{build_control_costs, NavigationClass};
    let (mut w, _) = test_world();
    w.width = 32;
    w.height = 32;
    w.floors = vec![33; 32 * 32];
    w.base_blocks = vec![0; 32 * 32];
    let origin = (10 << 16) | 10;
    let east = (11 << 16) | 10;
    let around = || {
        let costs = build_control_costs(&w, NavigationClass::for_control(0), 1);
        [(9, 10), (11, 10), (10, 9), (10, 11), (9, 9)].map(|(x, y)| costs.terrain[x + y * 32])
    };
    assert_eq!(around(), [1; 5]);
    insert_wall_at_team(&w, origin, 216, 2, 320.);
    after_placement(&w, origin, &[0]);
    assert_eq!(around(), [7, 7, 7, 7, 1]);
    remove_building_from_world(&w, origin).unwrap();
    assert_eq!(around(), [7, 7, 7, 7, 1]);
    let conveyor = crate::game::block_names::block_id_from_name("conveyor").unwrap();
    insert_wall_at_team(&w, east, conveyor, 1, 45.);
    after_placement(&w, east, &[0]);
    assert_eq!(around(), [7, 1, 7, 7, 1]);
    w.strategy.near_solid.write().clear();
    assert_eq!(around(), [1; 5]);
}

#[test]
fn retiring_linked_tiles_preserves_the_costs_seen_during_column_order_removal() {
    use crate::network::buildings::{
        construction::block_footprint, placement::remove_building_from_world,
    };
    use crate::network::combat::enemy::{build_control_costs, NavigationClass};
    for (size, block) in (1..=5).zip([216, 217, 315, 365, 375]) {
        let (mut w, _) = test_world();
        w.width = 32;
        w.height = 32;
        w.floors = vec![33; 32 * 32];
        w.base_blocks = vec![0; 32 * 32];
        let origin = (10 << 16) | 10;
        let area = block_footprint(&w, origin, block).unwrap();
        assert_eq!(area.len(), size * size);
        insert_wall_at_team(&w, origin, block, 2, 320.);
        w.tiles.get_mut(&origin).unwrap().occupied = area;
        after_placement(&w, origin, &[0]);
        remove_building_from_world(&w, origin).unwrap();
        let costs = build_control_costs(&w, NavigationClass::for_control(0), 1);
        let start = 10 - (size - 1) / 2;
        let end = start + size - 1;
        for y in start - 1..=end + 1 {
            for x in start - 1..=end + 1 {
                let corner = (x < start || x > end) && (y < start || y > end);
                let clear = corner || (x, y) == (10, 10) || (x, y) == (end, end);
                assert_eq!(
                    costs.terrain[x + y * 32],
                    if clear { 1 } else { 7 },
                    "{block} ({x},{y})"
                );
            }
        }
    }
}
