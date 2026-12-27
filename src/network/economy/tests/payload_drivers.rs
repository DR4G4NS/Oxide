use super::{ducts::record, erekir_test_world, erekir_tile};
use crate::{
    game::content::block_health,
    network::{
        buildings::{block_footprint, driver::config, payload::Motion},
        codec::Writes,
        economy::initialize_received_unit_payload,
        outbound::NOOP,
        simulation::simulate_payload_mass_drivers,
        world::{CarriedBuildPayload, CarriedPayload},
    },
};
use std::collections::HashMap;

const A: i32 = (9 << 16) | 8;
const B: i32 = (23 << 16) | 25;
const C: i32 = (7 << 16) | 23;
const D: i32 = (22 << 16) | 8;
fn run(data: &mut Vec<u8>, id: i16, case: i32) -> usize {
    let world = erekir_test_world();
    let order: &[i32] = match case {
        0 => &[A, D],
        1 => &[A, B, C, D],
        _ => &[D, C, B, A],
    };
    data.write_s(id).unwrap();
    data.write_b(order.len() as u8).unwrap();
    for (i, &p) in order.iter().enumerate() {
        let mut t = erekir_tile(p, id, i as u8);
        t.generation = (i + 1) as u64;
        t.occupied = block_footprint(&world, p, id).unwrap();
        world.tiles.insert(p, t);
        data.write_i(p).unwrap();
    }
    let mut received = 0;
    let mut supplied = 0;
    for tick in 1..=1440i32 {
        let dt = if case == 2 {
            [0.5, 1., 1.25, 1.5, 2.][(tick % 5) as usize]
        } else {
            1.
        };
        data.write_f(dt).unwrap();
        let mut power = HashMap::new();
        for (i, &p) in order.iter().enumerate() {
            let phase = tick + i as i32 * 37;
            let link = if p == D || case == 2 && phase % 309 < 40 {
                -1
            } else if case == 2 && p == C && tick % 321 >= 210 {
                A
            } else {
                D
            };
            let supply = if case == 0 {
                1.
            } else {
                match phase % 263 {
                    0..=24 => 0.,
                    25..=73 => 0.5,
                    _ => 1.,
                }
            };
            let on = case == 0 || phase % 279 > 16;
            let boost = case == 2 && phase % 183 >= 109;
            let mut t = world.tiles.get_mut(&p).unwrap();
            t.enabled = on;
            t.power_stored = supply;
            power.insert(p, supply);
            if boost {
                t.modifiers.apply_boost(1.5, 2.);
            }
            t.modifiers.update(dt);
            t.config = config(p, link).unwrap();
            let remove = p == D
                && t.payload.is_some()
                && tick % 55 == 0
                && !Motion::get(&t).launcher.unwrap().loaded;
            if remove {
                t.payload = None;
                received += 1;
            }
            let add = p != D && t.payload.is_none() && (tick == 1 || phase % 71 == 0);
            if add {
                let mut wall = erekir_tile(0, 216, 0);
                wall.health = block_health(216);
                t.payload = Some(Box::new(CarriedPayload::Build(CarriedBuildPayload {
                    tile: wall,
                    version: 0,
                    sync: vec![],
                })));
                let (x, y) = crate::network::economy::building_center(p, id);
                initialize_received_unit_payload(&mut t, x, y, 0.);
                supplied += 1;
            }
            data.write_i(link).unwrap();
            data.write_f(supply).unwrap();
            data.write_bool(on).unwrap();
            data.write_bool(boost).unwrap();
            data.write_bool(remove).unwrap();
            data.write_bool(add).unwrap();
        }
        simulate_payload_mass_drivers(&world, &NOOP, dt, &power);
        let mut count = 0;
        for &p in order {
            let t = world.tiles.get(&p).unwrap().clone();
            let state = Motion::get(&t);
            assert!(state.valid(id));
            let d = state.launcher.unwrap();
            data.write_f(d.length).unwrap();
            data.write_f(d.delay.max(0.)).unwrap();
            data.write_b(d.queue.len() as u8).unwrap();
            for (q, _) in d.queue {
                data.write_i(q).unwrap();
            }
            count += usize::from(t.payload.is_some());
            record(data, &world, p, tick);
            if tick % 137 == 0 {
                let json = serde_json::to_vec(&t).unwrap();
                world
                    .tiles
                    .insert(p, serde_json::from_slice(&json).unwrap());
            }
        }
        assert_eq!(supplied, received + count);
    }
    assert!(received > 0, "no cargo for {id} case {case}");
    received
}

#[test]
fn both_payload_drivers_track_queues_charge_alignment_and_recoil() {
    let mut data = vec![];
    let mut delivered = 0;
    for id in [402, 403] {
        for case in 0..3 {
            delivered += run(&mut data, id, case);
        }
    }
    assert!(delivered >= 12);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("payload-drivers.bin"), data).unwrap();
    }
}
