mod removal;
use super::*;
use crate::network::{
    buildings::payload_conveyor as belts, outbound::capture::CapturedPackets,
    protocol::UNIT_SPAWN_PACKET_ID,
};

/// Exercise both production exits. A capped passenger stays inside and
/// consumes no discharge draws. Uncapped kinds bypass the same limit.
#[test]
fn passenger_discharge_preserves_velocity_rng_and_spawn_notification() {
    let mut bytes = Vec::new();
    let (mut cases, mut launches) = (0, 0);
    let key = (18 << 16) | 16;
    for &(kind, _) in crate::game::unit_types::UNIT_NAMES {
        if crate::game::unit_types::unit_type_internal(kind) {
            continue;
        }
        for (lane, block) in [377, 398].into_iter().enumerate() {
            for (team, cap) in [(1, 8), (2, 8), (1, 0)] {
                let mut world = erekir_test_world();
                let floor = if crate::game::content::unit_movement(kind).naval {
                    21
                } else {
                    33
                };
                world.floors.fill(floor);
                {
                    let mut rules = world.wave_rules.write();
                    rules.unit_cap = cap;
                    rules.unit_cap_variable = false;
                }
                let seed = -714985_i64 + i64::from(cases) * 89;
                world
                    .game_state
                    .extras
                    .destruction
                    .lock()
                    .rand
                    .set_seed(seed);
                let state = || {
                    world
                        .game_state
                        .extras
                        .destruction
                        .lock()
                        .rand
                        .clone()
                        .next_long()
                };
                let mut tile = erekir_tile(key, block, 0);
                tile.team = team;
                let mut unit = factories::new_passenger(&world, &tile, kind).unwrap();
                let created = state();
                let original = unit.id;
                unit.velocity_x = 1.25;
                unit.velocity_y = -0.75;
                tile.payload = Some(Box::new(CarriedPayload::Unit(unit)));
                let out = CapturedPackets::default();
                if lane == 0 {
                    tile.payload_accum = vec![12., 0.];
                    world.tiles.insert(key, tile);
                    assert!(move_out_payload(&world, &out, key, 1.));
                } else {
                    belts::receive(&mut tile, None, 0.);
                    world.tiles.insert(key, tile);
                    let interval = crate::game::building::payload(block).unwrap().move_time;
                    for tick in [interval - 1., interval] {
                        *world.game_state.simulation_time.write() = tick;
                        belts::advance(&world, &out, 1.);
                    }
                }
                let payload = world.tiles.get(&key).unwrap().payload.clone();
                let allowed = cap > 0 || !crate::game::unit_types::unit_type_use_unit_cap(kind);
                assert_eq!(
                    payload.is_none(),
                    allowed,
                    "kind={kind} team={team} block={block} cap={cap}"
                );
                assert_eq!(world.enemies.len(), usize::from(allowed));
                let unit = if let Some(passenger) = payload {
                    assert_eq!(created, state());
                    let CarriedPayload::Unit(passenger) = *passenger else {
                        unreachable!()
                    };
                    passenger
                } else {
                    launches += 1;
                    world.enemies.iter().next().unwrap().clone()
                };
                assert_eq!(unit.id, original);
                bytes.write_s(kind).unwrap();
                bytes.write_s(block).unwrap();
                bytes.write_b(team).unwrap();
                bytes.write_i(cap).unwrap();
                bytes.write_l(seed).unwrap();
                bytes.write_l(created).unwrap();
                bytes.write_i(unit.id).unwrap();
                bytes.write_s(floor).unwrap();
                for value in [
                    unit.x,
                    unit.y,
                    unit.rotation,
                    unit.velocity_x,
                    unit.velocity_y,
                ] {
                    bytes.write_f(value).unwrap();
                }
                bytes.write_bool(allowed).unwrap();
                bytes.write_l(state()).unwrap();
                let packets = out.0.lock();
                let mut spawns = packets.iter().filter(|p| p[0] == UNIT_SPAWN_PACKET_ID);
                let packet = spawns.next();
                assert_eq!(packet.is_some(), allowed);
                assert!(spawns.next().is_none());
                let packet = packet.map_or(&[][..], Vec::as_slice);
                bytes.write_s(packet.len() as i16).unwrap();
                bytes.extend(packet);
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 402);
    assert_eq!(launches, 284);
    if let Some(dir) = std::env::var_os("OXIDE_DUMP_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(dir).join("discharge.bin"), bytes).unwrap();
    }
}

/// A passenger already occupies a place on the team. A drop from Oct
/// bypasses the production cap and uses a random position instead of a push.
#[test]
fn oct_drops_restore_foot_positions_and_keep_the_passengers_velocity() {
    let mut data = Vec::new();
    let mut kinds = 0;
    for &(kind, _) in crate::game::unit_types::UNIT_NAMES {
        let legs = crate::game::unit_types::unit_stats(kind).unwrap().leg_count;
        if legs == 0 && !matches!(kind, 0 | 15 | 25) {
            continue;
        }
        kinds += 1;
        for (i, rotation) in [0., 90., 143.75, 270.].into_iter().enumerate() {
            let seed = (i64::from(kind) + 1) * 71 + i as i64;
            let mut world = erekir_test_world();
            let floor = if crate::game::content::unit_movement(kind).naval {
                21
            } else {
                33
            };
            world.floors.fill(floor);
            world.wave_rules.write().unit_cap = 1;
            world.wave_rules.write().unit_cap_variable = false;
            let oct = EnemyUnit {
                id: 250,
                unit_type: 24,
                team: 1,
                rotation,
                x: 224.,
                y: 224.,
                ..Default::default()
            };
            let mut passenger = passenger_body(&world, kind, 1, 251, 0.).unwrap();
            passenger.velocity_x = 0.75;
            passenger.velocity_y = -1.25;
            world
                .game_state
                .extras
                .destruction
                .lock()
                .rand
                .set_seed(seed);
            assert!(payload::drop_passenger(&world, &oct, passenger).is_some());
            let body = world.enemies.iter().next().unwrap().clone();
            assert_ne!(body.id, 251);
            assert_eq!(
                (body.rotation, body.velocity_x, body.velocity_y),
                (rotation, 0.75, -1.25)
            );
            assert!((body.x - oct.x).hypot(body.y - oct.y) <= 2.0001);
            data.write_s(kind).unwrap();
            data.write_s(floor).unwrap();
            data.write_f(rotation).unwrap();
            data.write_l(seed).unwrap();
            data.write_l(
                world
                    .game_state
                    .extras
                    .destruction
                    .lock()
                    .rand
                    .clone()
                    .next_long(),
            )
            .unwrap();
            for v in [body.x, body.y, body.velocity_x, body.velocity_y] {
                data.write_f(v).unwrap();
            }
            data.write_b(legs).unwrap();
            if legs > 0 {
                let contact = world
                    .game_state
                    .extras
                    .ground_contacts
                    .get(&body.id)
                    .unwrap();
                data.write_f(contact.base_angle).unwrap();
                data.write_f(contact.distance).unwrap();
                assert_eq!(contact.feet.len(), usize::from(legs));
                for &(x, y) in &contact.feet {
                    data.write_f(x).unwrap();
                    data.write_f(y).unwrap();
                }
            }
        }
    }
    assert_eq!(kinds, 13);
    if let Some(dir) = std::env::var_os("OXIDE_DUMP_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(dir).join("oct-drops.bin"), data).unwrap();
    }
}
