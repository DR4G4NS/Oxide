mod boost;
mod reacquire;
mod targets;
use super::{authority_tests::authority_world, *};
use crate::{
    compat_target::SimulationVersion,
    game::{
        mounts::weapon_mounts,
        unit_types::{unit_stats, UNIT_COUNT},
    },
    network::{
        buildings::construction::{block_footprint, building_world_center},
        codec::Writes,
        combat::mounts,
        outbound::NOOP,
        world::DynamicTile,
    },
};
#[test]
fn commanded_pursuit_matches_aim_and_motion_against_units_and_buildings() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        compare(version, false);
    }
}

#[test]
fn automatic_targeting_and_patrol_resume_on_the_same_frame() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        compare(version, true);
    }
}

fn compare(version: SimulationVersion, automatic: bool) {
    let mut data = Vec::new();
    let mut routes = 0;
    let mut ticks = 0;
    let mut rotations = 0;
    for kind in 0..UNIT_COUNT as i16 {
        let Some(s) = unit_stats(kind)
            .filter(|s| s.command_ai && s.commands & 1 != 0 && !s.internal && s.mounts != 0)
        else {
            continue;
        };
        let weapons: Vec<_> = weapon_mounts(kind)
            .iter()
            .filter(|w| mounts::controlled(w) && w.ai_controllable && !w.no_attack)
            .collect();
        if weapons.is_empty() {
            continue;
        }
        let pulse = crate::game::abilities::field(kind, crate::game::abilities::STATUS).is_some();
        if automatic
            && !matches!(
                kind,
                0 | 5 | 11 | 15 | 16 | 18 | 23 | 25 | 31 | 38 | 42 | 45
            )
        {
            continue;
        }
        for mode in if automatic { 4..9 } else { 0..4 } {
            let mut world = authority_world();
            world.game_state.simulation_version = version;
            let floor = if s.water_move { 22 } else { 33 };
            world.width = 112;
            world.height = 112;
            world.floors = vec![floor; 112 * 112];
            world.base_blocks = vec![0; 112 * 112];
            world.overlays = vec![0; 112 * 112];
            world.base_centers = vec![false; 112 * 112];
            let id = spawn_unit_world(&world, kind, 1, 248., 425., 137.).unwrap();
            let mut order = fresh_command_order(id, 0);
            order.stances = 1 << 1;
            let target = match mode {
                0 | 1 | 4..=8 => {
                    let foe = spawn_unit_world(
                        &world,
                        if matches!(mode, 1 | 5) { 15 } else { 0 },
                        2,
                        566.,
                        464.,
                        0.,
                    )
                    .unwrap();
                    // A ground target must remain alive for the entire replay,
                    // including when a leg unit steps on it with hold fire set.
                    world.enemies.get_mut(&foe).unwrap().health = 1_000_000.;
                    order.target_id = foe;
                    order.target_kind = 2;
                    (566., 464.)
                }
                _ => {
                    let block = if mode == 2 { 216 } else { 217 };
                    let position = (71 << 16) | 58;
                    let occupied = block_footprint(&world, position, block).unwrap();
                    for p in &occupied {
                        world.tile_footprint.insert(*p, position);
                    }
                    world.tiles.insert(
                        position,
                        DynamicTile {
                            position,
                            team: 2,
                            block,
                            occupied,
                            health: 1_000_000.,
                            ..Default::default()
                        },
                    );
                    order.target_id = position;
                    order.target_kind = 1;
                    building_world_center(position, block)
                }
            };
            order.target_x = Some(target.0);
            order.target_y = Some(target.1);
            let foe = order.target_id;
            if automatic {
                clear_order_active_target(&mut order);
                if mode >= 6 {
                    order.target_x = Some(710.);
                    order.target_y = Some(425.);
                }
                if matches!(mode, 6 | 7) {
                    order.stances |= 1 << 3;
                }
                if matches!(mode, 5 | 7 | 8) {
                    order.stances |= 1 << 2;
                }
            }
            world.unit_orders.insert(id, order);
            routes += 1;
            data.write_s(kind).unwrap();
            data.write_i(id).unwrap();
            data.write_s(floor).unwrap();
            data.write_i(mode).unwrap();
            data.write_i(foe).unwrap();
            data.write_i(weapons.len() as i32).unwrap();
            for w in &weapons {
                data.write_b(w.index).unwrap();
            }
            let duration = if automatic { 480 } else { 600 };
            data.write_i(duration).unwrap();
            crate::network::buildings::construction::index_world(&mut world);
            for tick in 1..=duration {
                *world.game_state.simulation_time.write() = 1000. + tick as f32;
                world
                    .game_state
                    .world_ticks
                    .store(tick as u64, Ordering::Relaxed);
                if automatic {
                    let x = 282. + ((tick - 195) as f32).abs() * 1.6;
                    let y = 408. + ((tick % 100) - 50i32).abs() as f32 * 0.25;
                    data.write_f(x).unwrap();
                    data.write_f(y).unwrap();
                    if tick == 301 {
                        world.enemies.remove(&foe);
                    } else if let Some(mut foe) = world.enemies.get_mut(&foe) {
                        foe.x = x;
                        foe.y = y;
                    }
                } else if mode < 2 {
                    let mut foe = world.enemies.get_mut(&foe).unwrap();
                    foe.x = 566. - (tick % 400) as f32 * 0.125;
                    foe.y = 396. + ((tick % 320) - 160i32).abs() as f32 * 0.425;
                    data.write_f(foe.x).unwrap();
                    data.write_f(foe.y).unwrap();
                }
                collision::sample_motion(&world, 1.);
                if pulse {
                    let mut unit = world.enemies.get_mut(&id).unwrap();
                    tick_unit_statuses_with_floor(&mut unit, &world, 1.);
                }
                let snap = world.enemies.get(&id).unwrap().clone();
                let changed = unit_orders::drive_order(&world, &NOOP, &snap, 1.);
                assert!(changed || automatic);
                if pulse {
                    crate::network::combat::enemy::apply_enemy_support_abilities(&world, &NOOP, 1.);
                }
                if s.can_boost {
                    crate::network::simulation::units::finish_elevation(&world, 1.);
                }
                super::wave_tests::focus::finish(&world, id, kind);
                let u = world.enemies.get(&id).unwrap().clone();
                super::wave_tests::focus::write_pose(&mut data, &world, &u, tick);
                let o = world.unit_orders.get(&id).unwrap();
                if automatic {
                    data.write_b(o.queue.len() as u8).unwrap();
                    data.write_i(o.target_id).unwrap();
                } else {
                    assert_eq!(o.target_id, foe);
                }
                for v in [
                    u.x,
                    u.y,
                    u.velocity_x,
                    u.velocity_y,
                    u.rotation,
                    u.elevation,
                    o.target_x.unwrap_or(-1.),
                    o.target_y.unwrap_or(-1.),
                ] {
                    assert!(v.is_finite());
                    data.write_f(v).unwrap();
                }
                let arm = world.game_state.extras.weapons.get(&id);
                for w in &weapons {
                    let cmd = arm
                        .as_ref()
                        .map(|a| a.mounts[w.index as usize].command)
                        .unwrap_or_default();
                    assert!(!cmd.shoot);
                    rotations += i32::from(cmd.rotate);
                    data.write_bool(cmd.rotate).unwrap();
                    data.write_f(cmd.aim.0).unwrap();
                    data.write_f(cmd.aim.1).unwrap();
                }
                ticks += 1;
            }
        }
    }
    eprintln!(
        "pursuit automatic={automatic} build={} routes={routes} ticks={ticks} rotations={rotations}",
        version.name()
    );
    let name = if automatic {
        assert_eq!((routes, ticks, rotations), (60, 28_800, 19_057));
        "watch"
    } else {
        assert_eq!((routes, ticks), (196, 117_600));
        let expected = match version {
            SimulationVersion::Current => 167_826,
            SimulationVersion::Previous => 167_736,
        };
        assert_eq!(rotations, expected);
        "pursuit"
    };
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join(format!("{name}-{}.bin", version.name())),
            data,
        )
        .unwrap();
    }
}
