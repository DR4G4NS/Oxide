//! Independent of the unit payload rule, a line destroys its input before
//! detonating its own stores. A deconstructor's work slot has no such call.
use super::*;
use crate::network::{
    buildings::{block_footprint, payload_conveyor, payload_production::fresh_build},
    combat::damage_building,
    economy::{building_center, initialize_received_unit_payload},
    simulation::simulate_payload_deconstructors,
};
use std::collections::HashMap;
const ORIGIN: i32 = (15 << 16) | 14;

#[test]
fn lost_payload_lines_destroy_their_incoming_building_before_the_holder() {
    let mut world = authority_world();
    world.floors.fill(33);
    let mut data = Vec::new();
    let mut totals = [0; 4];
    for enabled in [true, false] {
        for (index, host) in (398..=405).chain([408, 409, 417, 404, 405]).enumerate() {
            let working = index >= 11;
            for (mode, kind) in [345, 345, 290, 306].into_iter().enumerate() {
                world.puddles.clear();
                world.wave_rules.write().damage_explosions = enabled;
                world.wave_rules.write().unit_payload_explode = false;
                setup(&world, unit(0, 1, 1));
                let mut load = fresh_build(&world, 1, kind).unwrap();
                let CarriedPayload::Build(b) = &mut load else {
                    unreachable!()
                };
                b.sync.clear();
                match mode {
                    0 => b.tile.inventory = vec![(14, 10)],
                    1 => b.tile.inventory = vec![(15, 20)],
                    2 => {
                        b.tile.stored_liquid = 2;
                        b.tile.liquid_amount = 30.;
                    }
                    _ => b.tile.power_stored = 4000.,
                }
                let mut t = DynamicTile {
                    position: ORIGIN,
                    block: host,
                    team: 1,
                    enabled: true,
                    health: crate::game::content::block_health(host),
                    occupied: block_footprint(&world, ORIGIN, host).unwrap(),
                    payload: Some(Box::new(load)),
                    ..Default::default()
                };
                if matches!(host, 408 | 409) {
                    t.inventory = vec![(13, 18)];
                }
                if host <= 401 {
                    payload_conveyor::receive(&mut t, None, 0.);
                } else {
                    let (x, y) = building_center(ORIGIN, host);
                    initialize_received_unit_payload(&mut t, if working { x } else { 72. }, y, 0.);
                }
                world.tiles.insert(ORIGIN, t);
                if working {
                    simulate_payload_deconstructors(&world, &NOOP, 1., &HashMap::new());
                    assert!(crate::network::buildings::payload::processing_payload(
                        &world.tiles.get(&ORIGIN).unwrap()
                    ));
                }
                world
                    .game_state
                    .extras
                    .destruction
                    .lock()
                    .rand
                    .set_seed(1111);
                data.write_s(host).unwrap();
                data.write_b(mode as u8).unwrap();
                data.write_bool(working).unwrap();
                data.write_bool(enabled).unwrap();
                assert!(damage_building(&world, ORIGIN, 1_000_000.).unwrap().0);
                assert_eq!(world.tiles.get(&ORIGIN).unwrap().block, 0);
                let shots = observe_destruction(&world, &mut data);
                totals[0] += 1;
                totals[1] += shots;
                totals[2] += usize::from(world.enemies.get(&2).unwrap().health < 2500.);
                totals[3] += world.puddles.puddles.len();
            }
        }
    }
    assert_eq!(totals, [104, 547, 30, 62]);
    save("holder-death.bin", data);
}
