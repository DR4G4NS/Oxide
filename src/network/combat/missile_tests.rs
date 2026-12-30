//! Exercise the complete TimedKillUnit update, including movement on the
//! creation tick and the tick at which a missile expires.
mod cargo;
mod clocks;
mod scans;
mod shooters;
mod turns;

use super::{
    projectiles::spawn_launcher_unit,
    secondary::{Owner, Shot},
    tests::test_world,
    unit_combat::simulate_missile_units,
};
use crate::{
    game::unit_types::unit_missile_spec,
    network::{codec::Writes, outbound::NOOP, units::spawn_unit_world},
};

/// The fixture has one owner followed by its missile. Extract the actual
/// sync record from the normal encoder, including the ID and class byte.
fn sync_record(world: &crate::network::world::DynamicWorld, id: i32, bytes: &mut Vec<u8>) {
    let frames = crate::network::wire::encode::encode_enemy_entity_snapshots(world).unwrap();
    let packet = frames.last().unwrap();
    let mut key = id.to_be_bytes().to_vec();
    key.push(39);
    let start = packet
        .windows(5)
        .rposition(|v| v == key)
        .expect("missing missile record");
    bytes.write_s((packet.len() - start) as i16).unwrap();
    bytes.extend(&packet[start..]);
}

#[test]
fn launched_missiles_follow_moving_aim_until_expiry_or_shooter_loss() {
    let mut bytes = Vec::new();
    let mut frames = 0;
    let mut routes = 0;
    for bullet in [92, 104, 106, 186, 189, 192, 194] {
        for (scenario, angle) in [339.6875, 61.5, 252.375, 3.25].into_iter().enumerate() {
            let (mut world, _) = test_world();
            world.width = 128;
            world.height = 128;
            world.floors = vec![33; 128 * 128];
            world.overlays = vec![0; 128 * 128];
            world.base_blocks = vec![0; 128 * 128];
            world.base_centers = vec![false; 128 * 128];
            world.core_position = -1;
            let owner = spawn_unit_world(&world, 45, 2, 500., 500., angle).unwrap();
            let out = crate::network::outbound::capture::CapturedPackets::default();
            let origin = Owner {
                unit: if scenario == 0 { -1 } else { owner },
                ..Owner::team(2)
            };
            let id = Shot {
                owner: origin,
                kind: bullet,
                at: (512., 512.),
                angle,
                speed: 1.,
                life: 1.,
                damage: None,
            }
            .create(&world, &out)
            .unwrap();
            let kind = world.enemies.get(&id).unwrap().unit_type;
            let spec = unit_missile_spec(kind).unwrap();
            assert_eq!(
                spec.target_range,
                crate::game::unit_types::unit_stats(kind).unwrap().max_range
            );
            bytes.write_s(bullet).unwrap();
            bytes.write_s(kind).unwrap();
            bytes.write_i(id).unwrap();
            bytes.write_f(angle).unwrap();
            bytes.write_b(scenario as u8).unwrap();
            let packets = out.0.into_inner();
            assert_eq!(packets.len(), 1);
            assert_eq!(
                packets[0][0],
                crate::network::protocol::UNIT_SPAWN_PACKET_ID
            );
            assert_eq!(&packets[0][1..5], &id.to_be_bytes());
            bytes.write_b(packets.len() as u8).unwrap();
            for packet in packets {
                bytes.write_s(packet.len() as i16).unwrap();
                bytes.extend(packet);
            }
            sync_record(&world, id, &mut bytes);
            let mut age = 0.;
            let mut step = 0;
            loop {
                step += 1;
                let dt = if scenario == 3 {
                    [0.5, 1.25, 0.75, 1.][step % 4]
                } else {
                    1.
                };
                let aim = match scenario {
                    0 | 1 => (980., 200.),
                    _ => (
                        200. + (step % 191) as f32 * 3.,
                        900. - (step % 97) as f32 * 6.,
                    ),
                };
                if scenario == 2 && step == 32 {
                    world.enemies.remove(&owner);
                    world.unregister_unit_group(owner);
                }
                world.weapon_aims.insert((false, owner), aim);
                if matches!(step, 2 | 11 | 31 | 33 | 77 | 151) {
                    super::checkpoint::replay::reload_body(&world, id);
                    super::checkpoint::replay::interrupt(&world);
                }
                age += dt;
                *world.game_state.simulation_time.write() = 240. + age;
                assert!(simulate_missile_units(&world, &NOOP, dt));
                frames += 1;
                bytes.write_f(dt).unwrap();
                bytes.write_f(aim.0).unwrap();
                bytes.write_f(aim.1).unwrap();
                {
                    let body = world.enemies.get(&id);
                    assert_eq!(
                        body.is_some(),
                        age < spec.lifetime,
                        "missile={kind} age={age}"
                    );
                    bytes.write_b(u8::from(body.is_some())).unwrap();
                    let Some(m) = body else { break };
                    for field in [
                        m.x,
                        m.y,
                        m.velocity_x,
                        m.velocity_y,
                        m.rotation,
                        m.timed_kill().age,
                    ] {
                        assert!(field.is_finite());
                        bytes.write_f(field).unwrap();
                    }
                }
                if matches!(step, 1 | 2 | 11 | 31 | 33 | 77 | 151) {
                    sync_record(&world, id, &mut bytes);
                }
            }
            routes += 1;
        }
    }
    assert_eq!((routes, frames), (28, 6130));
    eprintln!("Missile flights routes={routes} frames={frames}");
    if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("missiles.bin"), bytes).unwrap();
    }
}

#[test]
fn missile_locks_use_building_centers_discovery_and_shooter_intent() {
    use super::{tests::insert_wall_at_team, unit_combat::missile_proximity_target};
    use crate::network::world::ProjectileHit;
    let mut data = Vec::new();
    let mut cases = 0;
    let mut hits = 0;
    let pos = (16 << 16) | 16;
    for kind in [46, 53, 55, 65, 66, 67, 68] {
        let (mut world, _) = test_world();
        world.core_position = -1;
        let id = spawn_unit_world(&world, kind, 1, 128., 128., 0.).unwrap();
        let mut missile = world.enemies.get(&id).unwrap().clone();
        let spec = unit_missile_spec(kind).unwrap();
        for block in [216, 217, 257, 266, 302, 345, 346, 349, 430] {
            for scenario in 0..8 {
                let team = match scenario {
                    2 => 1,
                    3 | 4 => 0,
                    _ => 2,
                };
                let aimed = scenario == 1;
                {
                    let mut rules = world.wave_rules.write();
                    rules.core_capture = scenario == 4;
                    rules.fog = scenario == 5 || scenario == 6;
                    rules.static_fog = scenario != 6;
                    rules.limit_map_area = scenario == 7;
                    rules.limit_x = 21;
                    rules.limit_y = 20;
                    rules.limit_width = 16;
                    rules.limit_height = 16;
                }
                insert_wall_at_team(&world, pos, block, team, 500.);
                data.write_s(kind).unwrap();
                data.write_s(block).unwrap();
                data.write_b(scenario).unwrap();
                for (dx, dy) in [
                    (-12., 0.),
                    (-9.99, 0.),
                    (-8., 0.),
                    (0., 0.),
                    (9., 3.),
                    (10., 0.),
                    (13.99, 4.),
                    (15., 4.),
                    (17.99, 4.),
                    (18., 4.),
                    (4., 16.),
                    (4., -11.),
                ] {
                    missile.x = 128. + dx;
                    missile.y = 128. + dy;
                    let acquired =
                        missile_proximity_target(&world, &missile, spec, aimed.then_some(pos));
                    assert!(acquired.is_none() || acquired == Some(ProjectileHit::Building(pos)));
                    if acquired.is_some() {
                        hits += 1;
                    }
                    data.write_f(missile.x).unwrap();
                    data.write_f(missile.y).unwrap();
                    data.write_bool(acquired.is_some()).unwrap();
                    cases += 1;
                }
                world.tiles.clear();
            }
        }
    }
    assert_eq!(cases, 6048);
    assert_eq!(hits, 1110);
    if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("missile-locks.bin"), data).unwrap();
    }
}

fn compare_replacements(trace: &mut Vec<u8>, profile: crate::compat_target::SimulationVersion) {
    use super::tests::insert_wall_at_team;
    use crate::network::units::StatusContainer;
    let position = (17 << 16) | 16;
    for bullet in [92, 104, 106, 186, 189, 192, 194] {
        for replace in [false, true] {
            let (mut world, _) = test_world();
            world.floors.fill(33);
            world.core_position = -1;
            world.game_state.simulation_version = profile;
            let owner = spawn_unit_world(&world, 45, 1, 64., 64., 0.).unwrap();
            let id =
                spawn_launcher_unit(&world, bullet, 1, Some(owner), None, 128., 128., 0.).unwrap();
            {
                let mut missile = world.enemies.get_mut(&id).unwrap();
                missile.velocity_x = 0.;
                missile.velocity_y = 0.;
                // Prevent the proximity weapon from firing immediately.
                missile.apply_status(crate::game::status::STATUS_DISARMED, 8.);
            }
            insert_wall_at_team(&world, position, 257, 2, 45.);
            world.tiles.get_mut(&position).unwrap().generation = 91;
            trace.write_s(bullet).unwrap();
            trace.write_i(id).unwrap();
            trace.write_bool(replace).unwrap();
            for tick in 1..=2 {
                if tick == 2 {
                    super::checkpoint::replay::reload_body(&world, id);
                    if replace {
                        insert_wall_at_team(&world, position, 257, 2, 45.);
                        world.tiles.get_mut(&position).unwrap().generation = 92;
                    }
                }
                world
                    .weapon_aims
                    .insert((false, owner), (if tick == 1 { 136. } else { 240. }, 128.));
                *world.game_state.simulation_time.write() = 240. + tick as f32;
                simulate_missile_units(&world, &NOOP, 1.);
                let missile = world
                    .enemies
                    .get(&id)
                    .expect("disarmed carrier before contact");
                let lock = missile.missile_target;
                assert_eq!(
                    lock.map(|l| l.generation),
                    (tick == 1 || !replace).then_some(91),
                    "bullet={bullet}, tick={tick}, replace={replace}"
                );
                trace.write_bool(lock.is_some()).unwrap();
                trace.write_f(missile.x).unwrap();
                trace.write_f(missile.y).unwrap();
            }
        }
    }
}

#[test]
fn missiles_retain_locks_between_scans_and_trigger_one_death_weapon() {
    use super::{projectiles::simulate_projectiles, tests::insert_wall_at_team};
    use crate::compat_target::SimulationVersion;
    for profile in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut trace = Vec::new();
        let mut counts = [0; 5];
        for bullet in [92, 104, 106, 186, 189, 192, 194] {
            for mode in 0..10 {
                let (mut world, _) = test_world();
                world.core_position = -1;
                world.floors.fill(33);
                world.game_state.simulation_version = profile;
                let owner = spawn_unit_world(&world, 45, 1, 64., 64., 0.).unwrap();
                let victim =
                    spawn_unit_world(&world, if mode == 4 { 15 } else { 0 }, 2, 155., 128., 0.)
                        .unwrap();
                {
                    let mut v = world.enemies.get_mut(&victim).unwrap();
                    v.health = 100_000.;
                    v.shield = 9.;
                }
                world
                    .game_state
                    .extras
                    .destruction
                    .lock()
                    .rand
                    .set_seed(1111);
                let id = spawn_launcher_unit(&world, bullet, 1, Some(owner), None, 128., 128., 0.)
                    .unwrap();
                let kind = world.enemies.get(&id).unwrap().unit_type;
                let pos = (17 << 16) | 16;
                let block = match mode {
                    5..=7 => 257,
                    8 => 216,
                    9 => 217,
                    _ => 0,
                };
                if block != 0 {
                    insert_wall_at_team(&world, pos, block, 2, 50_000.);
                }
                trace.write_s(bullet).unwrap();
                trace.write_s(kind).unwrap();
                trace.write_i(id).unwrap();
                trace.write_b(mode).unwrap();
                trace.write_s(block).unwrap();
                counts[0] += 1;
                for tick in 1..=72 {
                    *world.game_state.simulation_time.write() = 240. + tick as f32;
                    let aim = if mode == 6 || mode == 7 && tick == 2 {
                        136.
                    } else {
                        240.
                    };
                    world.weapon_aims.insert((false, owner), (aim, 128.));
                    let x = match mode {
                        0 | 4 => 155.,
                        1 => 137.25,
                        2 if tick == 2 => 134.,
                        3 if tick == 5 => 144.,
                        _ => 260.,
                    };
                    world.enemies.get_mut(&victim).unwrap().x = x;
                    trace.write_f(x).unwrap();
                    trace.write_f(aim).unwrap();
                    if matches!(tick, 2 | 4 | 6) {
                        super::checkpoint::replay::reload_body(&world, id);
                        super::checkpoint::replay::interrupt(&world);
                    }
                    simulate_missile_units(&world, &NOOP, 1.);
                    let live = world.enemies.contains_key(&id);
                    simulate_projectiles(&world, &NOOP, 1.);
                    let (health, shield) = {
                        let v = world.enemies.get(&victim).unwrap();
                        (v.health, v.shield)
                    };
                    let splits = world
                        .enemies
                        .iter()
                        .filter(|m| m.entity_class == 39 && m.id != id)
                        .count();
                    trace.write_bool(live).unwrap();
                    trace.write_f(health).unwrap();
                    trace.write_f(shield).unwrap();
                    trace.write_s(splits as i16).unwrap();
                    trace.write_s(world.projectiles.len() as i16).unwrap();
                    counts[1] += 1;
                    if !live {
                        counts[2] += 1;
                        counts[3] += usize::from(health < 100_000.);
                        counts[4] += splits;
                        break;
                    }
                }
            }
        }
        // Scenarios, carrier ticks, detonations, shield penetrations, splits.
        assert_eq!(counts, [70, 1723, 61, 39, 45], "{profile:?}");
        compare_replacements(&mut trace, profile);
        if let Some(folder) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&folder)
                    .join(format!("missile-impacts-{}.bin", profile.name())),
                trace,
            )
            .unwrap();
        }
    }
}
