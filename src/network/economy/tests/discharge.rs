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
