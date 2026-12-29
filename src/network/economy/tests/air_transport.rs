//! A live pickup loses its neighbors. Update the held segment and then
//! place that same building in a different part of the map.
use super::{erekir_test_world, erekir_tile};
use crate::{
    compat_target::SimulationVersion,
    game::content::block_size,
    network::{
        buildings::{block_footprint, cargo, conveyor, duct, placement::after_placement, router},
        codec::Writes,
        economy::payload::{drop_last, flight, pickup_underneath},
        units::spawn_unit_world,
        world::{CarriedPayload, DynamicTile},
    },
};

const ORIGIN: i32 = (15 << 16) | 15;
const LAND: i32 = (25 << 16) | 25;

fn record(buf: &mut Vec<u8>, t: &DynamicTile) {
    let amount = match t.block {
        257..=260 => t.conveyor_items.len() as i32,
        280 => t.inventory.iter().map(|i| i.1).sum(),
        _ => t.stored_amount,
    };
    buf.write_i(amount).unwrap();
    match t.block {
        257 | 258 | 260 => {
            let belt = conveyor::Belt::of(t, &t.conveyor_items);
            for (i, (_, y)) in t.conveyor_items.iter().enumerate() {
                buf.write_f(belt.offset(i)).unwrap();
                buf.write_f(*y).unwrap();
            }
        }
        259 | 279 => {
            buf.write_i(t.stack_link).unwrap();
            buf.write_f(t.stack_cooldown).unwrap();
        }
        _ => buf.write_f(t.transport_progress).unwrap(),
    }
}

fn trace(buf: &mut Vec<u8>, ver: SimulationVersion, id: i16, dir: u8, mode: u8) {
    let mut w = erekir_test_world();
    w.floors.fill(33);
    w.core_position = -1;
    w.game_state.simulation_version = ver;
    w.wave_rules.write().unit_payload_update = mode != 0;
    let mut t = erekir_tile(ORIGIN, id, dir);
    t.generation = 2;
    t.occupied = block_footprint(&w, ORIGIN, id).unwrap();
    t.enabled = mode != 2;
    match id {
        257 | 258 | 260 => {
            assert_eq!(conveyor::set_stack(&mut t, 0, 2), 2);
        }
        259 | 279 => {
            if mode != 3 {
                assert_eq!(cargo::stack(&mut t, 0, 4), 4);
            }
            t.stack_cooldown = 0.85;
        }
        266 | 267 => assert!(router::insert(&mut t, Some(ORIGIN), 0)),
        272..=276 | 280 => {
            for _ in 0..if id == 280 { 10 } else { 1 } {
                assert!(duct::insert(&mut t, 0, dir));
            }
        }
        _ => unreachable!(),
    }
    w.tiles.insert(ORIGIN, t);
    after_placement(&w, ORIGIN, &[]);
    let offset = if block_size(id) == 2 { 4. } else { 0. };
    let carrier = spawn_unit_world(&w, 24, 1, 120. + offset, 120. + offset, 0.).unwrap();
    if mode == 4 {
        let source =
            crate::network::buildings::payload_production::fresh_build(&w, 1, 410).unwrap();
        w.enemies.get_mut(&carrier).unwrap().payloads.push(source);
    }
    pickup_underneath(&w, carrier, false).unwrap_or_else(|| panic!("pickup {id}"));
    assert!(!w.tiles.contains_key(&ORIGIN));
    {
        let mut u = w.enemies.get_mut(&carrier).unwrap();
        u.x = 200. + offset;
        u.y = 200. + offset;
    }
    buf.write_s(id).unwrap();
    buf.write_b(dir).unwrap();
    buf.write_b(mode).unwrap();
    for tick in 0..=32 {
        if tick > 0 {
            let dt = [1., 0.5, 1.25, 2.][tick % 4];
            *w.game_state.simulation_time.write() += dt;
            flight::tick(&w, dt);
        }
        let u = w.enemies.get(&carrier).unwrap();
        let CarriedPayload::Build(p) = u.payloads.last().unwrap() else {
            unreachable!()
        };
        record(buf, &p.tile);
    }
    let u = w.enemies.get(&carrier).unwrap().clone();
    assert!(drop_last(&w, &u).unwrap().placement.is_some(), "drop {id}");
    let placed = w.tiles.get(&LAND).unwrap();
    record(buf, &placed);
    assert_eq!(placed.rotation, dir);
    match id {
        257 | 258 | 260 => {
            let front = if matches!(mode, 1 | 3) { 1. } else { 0.4 };
            assert_eq!(placed.conveyor_items.len(), 2);
            assert_eq!(placed.conveyor_items[0], (0, front));
        }
        259 | 279 if mode != 3 => {
            assert_eq!(
                placed.stack_link,
                crate::network::economy::offset_position(LAND, (dir + 2) % 4)
            );
            assert_eq!(placed.stack_cooldown, 0.);
            assert_eq!(placed.conveyor_items.len(), 4);
        }
        259 | 279 => assert_eq!(placed.stack_link, -1),
        _ => {}
    }
}

#[test]
fn loaded_conveyors_keep_their_packets_and_reset_links_at_the_landing_site() {
    for ver in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut buf = Vec::new();
        for block in [
            257, 258, 259, 260, 266, 267, 272, 273, 274, 275, 276, 279, 280,
        ] {
            for dir in 0..4 {
                for mode in 0..if matches!(block, 279 | 280) { 5 } else { 4 } {
                    trace(&mut buf, ver, block, dir, mode);
                }
            }
        }
        if let Some(d) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&d).join(format!("air-transport-{}.bin", ver.name())),
                buf,
            )
            .unwrap();
        }
    }
}
