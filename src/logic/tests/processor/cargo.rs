//! Logic sees loose cargo, stored assembler parts and active scrap differently.
use super::*;
use crate::network::{
    buildings::{payload::Motion, payload_production::fresh_build},
    economy::is_unit_payload_block,
    outbound::NOOP,
    units::passenger_body,
    world::CarriedPayload,
};

fn record(trace: &mut Vec<u8>, reading: SensorValue) {
    let code = match reading {
        SensorValue::Num(n) => n as f32,
        SensorValue::Obj(LObject::Null) => f32::NAN,
        SensorValue::Obj(LObject::Block(id)) => 1000. + f32::from(id),
        SensorValue::Obj(LObject::UnitType(id)) => 2000. + f32::from(id),
        _ => panic!("unexpected reading"),
    };
    trace.write_f(code).unwrap();
}

#[test]
fn cargo_sensors_distinguish_inbound_stock_work_slots_and_assembler_counts() {
    let w = logic_test_world("cargo sensors");
    let view = WorldView {
        world: &w,
        processor_pos: 0,
        out: &NOOP,
    };
    let target = LVar::new_obj("target", LObject::Building(CELL));
    let mut trace = Vec::new();
    let mut samples = 0;
    let blocks = (377..=383)
        .chain(386..=396)
        .chain(398..=409)
        .chain(416..=417);
    for block in blocks {
        for mode in 0..=4 {
            if mode >= 3 && !matches!(block, 404 | 405) {
                continue;
            }
            if mode == 2 && is_unit_payload_block(block) {
                continue;
            }
            let cargo = match mode {
                0 => None,
                1 | 3 => Some(CarriedPayload::Unit(
                    passenger_body(&w, 38, 1, 77, 0.).unwrap(),
                )),
                _ => fresh_build(&w, 1, 216),
            };
            let mut tile = DynamicTile {
                position: CELL,
                block,
                team: 1,
                payload: cargo.map(Box::new),
                inventory: vec![(0, 5)],
                ..Default::default()
            };
            if matches!(block, 393..=395) {
                tile.payload_inventory = vec![(38, 2), (216, 3)];
            }
            if matches!(block, 404 | 405) {
                let mut m = Motion::get(&tile);
                m.inbound = matches!(mode, 1 | 2);
                m.store(&mut tile);
            }
            w.tiles.insert(CELL, tile);
            trace.write_s(block).unwrap();
            trace.write_b(mode).unwrap();
            for field in [LAccess::PayloadCount, LAccess::PayloadType] {
                record(&mut trace, view.sensor(&target, field));
            }
            for kind in [
                LObject::UnitType(38),
                LObject::UnitType(39),
                LObject::Block(216),
                LObject::Block(217),
                LObject::Item(0),
            ] {
                record(
                    &mut trace,
                    view.content_sensor(&LObject::Building(CELL), &kind),
                );
            }
            samples += 1;
        }
    }
    assert_eq!(samples, 86);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("cargo-sensors.bin"), trace).unwrap();
    }
}
