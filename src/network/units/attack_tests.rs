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
        compare(version);
    }
}

fn compare(version: SimulationVersion) {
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
        for mode in 0..4 {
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
                0 | 1 => {
                    let foe =
                        spawn_unit_world(&world, if mode == 0 { 0 } else { 15 }, 2, 566., 464., 0.)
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
            let duration = 600;
            data.write_i(duration).unwrap();
            for tick in 1..=duration {
                *world.game_state.simulation_time.write() = 1000. + tick as f32;
                world
                    .game_state
                    .world_ticks
                    .store(tick as u64, Ordering::Relaxed);
                if mode < 2 {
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
                assert!(unit_orders::drive_order(&world, &NOOP, &snap, 1.));
                if pulse {
                    crate::network::combat::enemy::apply_enemy_support_abilities(&world, &NOOP, 1.);
                }
                if s.can_boost {
                    crate::network::simulation::simulate_unit_elevation(&world, 1.);
                }
                let u = world.enemies.get(&id).unwrap();
                let o = world.unit_orders.get(&id).unwrap();
                assert_eq!(o.target_id, foe);
                for v in [
                    u.x,
                    u.y,
                    u.velocity_x,
                    u.velocity_y,
                    u.rotation,
                    u.elevation,
                    o.target_x.unwrap(),
                    o.target_y.unwrap(),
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
        "pursuit build={} routes={routes} ticks={ticks} rotations={rotations}",
        version.name()
    );
    assert_eq!((routes, ticks), (196, 117_600));
    let expected = match version {
        SimulationVersion::Current => 167_826,
        SimulationVersion::Previous => 167_736,
    };
    assert_eq!(rotations, expected);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join(format!("pursuit-{}.bin", version.name())),
            data,
        )
        .unwrap();
    }
}
