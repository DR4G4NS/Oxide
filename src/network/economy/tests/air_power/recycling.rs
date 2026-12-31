//! A deconstructor in a hold has a live power graph and no neighbours.
use super::*;
use crate::network::{
    buildings::{payload::Motion, payload_production::fresh_build},
    economy::{carried_payload_requirements, spec::inventory_count},
    units::passenger_body,
};

#[test]
fn in_flight_deconstruction_follows_the_carrier_grid_and_update_rule() {
    let mut data = vec![];
    let (mut checks, mut charged, mut refunds, mut bodies) = (0, 0, 0, 0);
    for block in [404, 405] {
        for kind in 1..=4 {
            for mode in 0..4 {
                let w = erekir_test_world();
                let mut machine = build(block, 0, 0);
                let CarriedPayload::Build(holder) = &mut machine else {
                    unreachable!()
                };
                let t = &mut holder.tile;
                let input = if kind % 2 == 1 {
                    CarriedPayload::Unit(passenger_body(&w, 38, 1, w.next_entity_id(), 0.).unwrap())
                } else {
                    fresh_build(&w, 1, 216).unwrap()
                };
                let (_, requirements) = carried_payload_requirements(&input).unwrap();
                t.payload = Some(Box::new(input));
                t.payload_rotation = 27.;
                let mut motion = Motion::get(t);
                motion.inbound = kind <= 2;
                if motion.inbound {
                    motion.x = 6.;
                    motion.y = 8.;
                } else {
                    t.payload_accum = vec![0.5; requirements.len()];
                    t.payload_progress = 0.375;
                }
                motion.store(t);
                let mut hold = vec![machine, build(306, 0, 4)];
                if mode != 1 {
                    hold.push(build(410, 0, 0));
                }
                let id = spawn_unit_world(&w, 24, 1, 100., 100., 0.).unwrap();
                let mut carrier = w.enemies.get(&id).unwrap().clone();
                carrier.payloads = hold.clone();
                assert!(payload_used(&carrier) <= payload_capacity(24));
                data.write_s(block).unwrap();
                data.write_b(kind).unwrap();
                data.write_b(mode).unwrap();
                for tick in 0..540 {
                    let enabled = mode != 3 || tick >= 80;
                    let update = match mode {
                        2 => !(33..271).contains(&tick),
                        3 => tick > 13,
                        _ => true,
                    };
                    w.wave_rules.write().unit_payload_update = update;
                    let CarriedPayload::Build(m) = &mut hold[0] else {
                        panic!()
                    };
                    m.tile.enabled = enabled;
                    let dt = [1., 0.5, 1.5, 0.75, 1.25][tick % 5];
                    let x = 100. + (tick % 40) as f32;
                    let y = 100. + (tick / 40) as f32;
                    flight::advance_hold(&w, &mut hold, (x + 0.25 * dt, y - 0.5 * dt, 0.), dt);
                    let CarriedPayload::Build(m) = &hold[0] else {
                        panic!()
                    };
                    let CarriedPayload::Build(cell) = &hold[1] else {
                        panic!()
                    };
                    let t = &m.tile;
                    let state = Motion::get(t);
                    for f in [
                        state.x,
                        state.y,
                        t.payload_rotation,
                        t.payload_progress,
                        t.power_stored,
                        battery_status(&cell.tile),
                    ] {
                        data.write_f(f).unwrap();
                    }
                    data.write_b(if t.payload.is_none() {
                        0
                    } else if state.inbound {
                        1
                    } else {
                        2
                    })
                    .unwrap();
                    let passenger = match t.payload.as_deref() {
                        Some(CarriedPayload::Unit(u)) => [u.x, u.y, u.rotation],
                        _ => [-1.; 3],
                    };
                    for value in passenger {
                        data.write_f(value).unwrap();
                    }
                    let eff = t.modifiers.carried.unwrap().efficiency[0];
                    data.write_b(eff).unwrap();
                    charged += usize::from(eff > 0);
                    for item in 0..22 {
                        let n = inventory_count(&t.inventory, item);
                        data.write_i(n).unwrap();
                        refunds += usize::from(n > 0);
                    }
                    if tick % 30 == 29 {
                        let mut bytes = vec![];
                        write_carried_payload(&mut bytes, &hold[0]).unwrap();
                        data.write_i(bytes.len() as i32).unwrap();
                        data.extend(bytes);
                        bodies += 1;
                    }
                    checks += 1;
                }
            }
        }
    }
    assert_eq!((checks, charged, refunds, bodies), (17280, 597, 24774, 576));
    if let Some(dir) = std::env::var_os("OXIDE_AIR_POWER_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("air-scrap.bin"), data).unwrap();
    }
}
