//! An occupied holder can release a unit during removal. The position is
//! checked while the holder still occupies its footprint.
use super::*;
use crate::network::outbound::NOOP;
use crate::network::{
    buildings::{block_footprint, placement::remove_building_from_world},
    codec::{read_tcp_packet, Writes},
    combat::damage_building,
    economy::{building_center, initialize_received_unit_payload},
    simulation::simulate_payload_deconstructors,
};

const POS: i32 = (18 << 16) | 15;

fn run(buf: &mut Vec<u8>, host: i16, kind: i16, mode: u8) -> usize {
    let mut w = erekir_test_world();
    w.core_position = -1;
    w.floors.fill(33);
    {
        let mut r = w.wave_rules.write();
        r.unit_cap_variable = false;
        r.unit_cap = if mode == 2 { 0 } else { 8 };
        if mode == 3 {
            r.banned_units.push(kind);
        }
        r.unit_payload_explode = mode == 1;
    }
    let mut t = erekir_tile(POS, host, 0);
    t.health = crate::game::content::block_health(host);
    t.occupied = block_footprint(&w, POS, host).unwrap();
    for &p in &t.occupied {
        w.tile_footprint.insert(p, POS);
    }
    let mut u = factories::new_passenger(&w, &t, kind).unwrap();
    let original = u.id;
    let (x, y) = building_center(POS, host);
    u.x = x - if mode == 4 { 32. } else { 0. };
    u.y = y;
    u.rotation = 0.;
    u.velocity_x = 1.25;
    u.velocity_y = -0.75;
    t.payload = Some(Box::new(CarriedPayload::Unit(u)));
    if matches!(host, 398..=401) {
        belts::receive(&mut t, None, 0.);
    } else {
        initialize_received_unit_payload(&mut t, x, y, 0.);
    }
    if mode == 5 {
        let Some(CarriedPayload::Unit(passenger)) = t.payload.as_deref() else {
            unreachable!()
        };
        let mut other = factories::new_passenger(&w, &t, 0).unwrap();
        other.x = passenger.x;
        other.y = passenger.y;
        other.team = 2;
        w.enemies.insert(other.id, other);
    }
    w.tiles.insert(POS, t);
    if mode == 6 {
        simulate_payload_deconstructors(&w, &NOOP, 1., &std::collections::HashMap::new());
        assert!(crate::network::buildings::payload::processing_payload(
            &w.tiles.get(&POS).unwrap()
        ));
    }
    let seed = 123450 + i64::from(mode);
    w.game_state.extras.destruction.lock().rand.set_seed(seed);
    let _ = w.game_state.extras.take_calls();
    if mode == 1 || mode == 2 || mode == 6 {
        assert!(damage_building(&w, POS, 999_999.).unwrap().0);
    } else {
        remove_building_from_world(&w, POS).unwrap();
    }
    let bodies = w
        .enemies
        .iter()
        .filter(|u| u.team == 1)
        .map(|u| u.id)
        .collect::<Vec<_>>();
    let mut spawns: Vec<_> = w
        .game_state
        .extras
        .take_calls()
        .into_iter()
        .map(|p| read_tcp_packet(&p[..]).unwrap())
        .filter(|p| p[0] == UNIT_SPAWN_PACKET_ID)
        .collect();
    assert!(bodies.len() <= 1);
    assert_eq!(spawns.len(), bodies.len());
    if let Some(&id) = bodies.first() {
        assert_eq!(id, original);
        assert!(w.updating_unit_ids().contains(&id));
    }
    buf.write_s(host).unwrap();
    buf.write_s(kind).unwrap();
    buf.write_b(mode).unwrap();
    buf.write_i(original).unwrap();
    buf.write_bool(!bodies.is_empty()).unwrap();
    buf.write_l(
        w.game_state
            .extras
            .destruction
            .lock()
            .rand
            .clone()
            .next_long(),
    )
    .unwrap();
    let packet = spawns.pop().unwrap_or_default();
    buf.write_s(packet.len() as i16).unwrap();
    buf.extend_from_slice(&packet);
    bodies.len()
}

#[test]
fn a_removed_payload_holder_dumps_its_passenger_once_if_the_location_allows_it() {
    let mut data = Vec::new();
    let mut released = [0; 7];
    for host in (398..=405).chain([377, 380, 416, 417]) {
        for kind in [0, 5, 11, 15, 20] {
            for mode in 0..=6 {
                if mode == 6 && !matches!(host, 404 | 405) {
                    continue;
                }
                released[usize::from(mode)] += run(&mut data, host, kind, mode);
            }
        }
    }
    assert_eq!(released, [48, 48, 0, 0, 60, 36, 0]);
    if let Some(dir) = std::env::var_os("OXIDE_DUMP_FIXTURES") {
        std::fs::write(
            std::path::PathBuf::from(dir).join("lost-passengers.bin"),
            data,
        )
        .unwrap();
    }
}

#[test]
fn pickup_keeps_the_passenger_and_legacy_ids_cannot_replace_live_units() {
    use crate::network::buildings::placement::detach_building_from_world;
    for pickup in [true, false] {
        let w = erekir_test_world();
        let mut tile = erekir_tile(POS, 377, 0);
        tile.occupied = block_footprint(&w, POS, tile.block).unwrap();
        let mut passenger = factories::new_passenger(&w, &tile, 15).unwrap();
        (passenger.x, passenger.y) = building_center(POS, tile.block);
        let previous = passenger.id;
        let mut older = factories::new_passenger(&w, &tile, 0).unwrap();
        older.id = previous;
        older.team = 2;
        w.enemies.insert(previous, older);
        w.register_unit_group(previous);
        tile.payload = Some(Box::new(CarriedPayload::Unit(passenger)));
        w.tiles.insert(POS, tile);
        if pickup {
            let t = detach_building_from_world(&w, POS).unwrap();
            assert!(matches!(t.payload.as_deref(),Some(CarriedPayload::Unit(u)) if u.id==previous));
            assert_eq!(w.enemies.len(), 1);
            assert!(w.game_state.extras.take_calls().is_empty());
        } else {
            remove_building_from_world(&w, POS).unwrap();
            assert_eq!(w.enemies.len(), 2);
            let id = w.enemies.iter().find(|u| u.team == 1).unwrap().id;
            assert_ne!(id, previous);
            assert_eq!(w.unit_orders.get(&id).unwrap().unit_id, id);
            assert!(remove_building_from_world(&w, POS).is_none());
            assert_eq!(w.game_state.extras.take_calls().len(), 1);
        }
        assert_eq!(w.enemies.get(&previous).unwrap().team, 2);
    }
}
