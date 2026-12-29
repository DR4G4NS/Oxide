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
    for (block, mode) in layouts() {
        w.tiles.insert(CELL, holder(&w, block, mode));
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
    assert_eq!(samples, 86);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("cargo-sensors.bin"), trace).unwrap();
    }
}

fn layouts() -> impl Iterator<Item = (i16, u8)> {
    (377..=383)
        .chain(386..=396)
        .chain(398..=409)
        .chain(416..=417)
        .flat_map(|block| {
            (0..=4).filter_map(move |mode| {
                if (mode >= 3 && !matches!(block, 404 | 405))
                    || (mode == 2 && is_unit_payload_block(block))
                {
                    return None;
                }
                Some((block, mode))
            })
        })
}

fn holder(w: &crate::network::world::DynamicWorld, block: i16, mode: u8) -> DynamicTile {
    let cargo = match mode {
        0 => None,
        1 | 3 => Some(CarriedPayload::Unit(
            passenger_body(w, 38, 1, w.next_entity_id(), 0.).unwrap(),
        )),
        _ => fresh_build(w, 1, 216),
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
        if mode >= 3 {
            let p = tile.payload.as_deref().unwrap();
            let (_, requirements) =
                crate::network::economy::carried_payload_requirements(p).unwrap();
            tile.payload_progress = 0.375;
            tile.payload_accum = vec![0.5; requirements.len()];
        }
    }
    tile
}

fn tag(p: Option<&CarriedPayload>) -> i16 {
    match p {
        None => 0,
        Some(CarriedPayload::Unit(u)) => 2000 + u.unit_type,
        Some(CarriedPayload::Build(b)) => 1000 + b.tile.block,
    }
}

#[test]
fn logic_pickup_respects_inbound_and_processing_slots() {
    use crate::network::{
        buildings::construction::block_footprint, outbound::capture::CapturedPackets,
        units::spawn_unit_world,
    };
    let w = logic_test_world("processor payload selection");
    *w.game_state.simulation_time.write() = 300.;
    let op = compile_for(
        "ucontrol payTake 0 0 0 0 0",
        true,
        true,
        w.game_state.simulation_version,
    )
    .0
    .unwrap();
    let mut data = vec![];
    let mut lifted = 0;
    let mut inner = 0;
    for (block, mode) in layouts() {
        for kind in [22, 23, 24, 52, 54, 58, 59, 60] {
            let mut b = holder(&w, block, mode);
            b.health = crate::game::content::block_health(block);
            b.occupied = block_footprint(&w, CELL, block).unwrap();
            w.tile_footprint.clear();
            for &cell in &b.occupied {
                w.tile_footprint.insert(cell, CELL);
            }
            w.tiles.insert(CELL, b);
            let id = spawn_unit_world(&w, kind, 1, 112., 112., 0.).unwrap();
            let mut state = ExecutorState::new(op.clone(), vec![]);
            state.privileged = true;
            state.bound_unit = Some(id);
            let out = CapturedPackets::default();
            state.run_tick(
                Some(&WorldView {
                    world: &w,
                    processor_pos: 0,
                    out: &out,
                }),
                1,
            );
            data.write_s(block).unwrap();
            data.write_b(mode).unwrap();
            data.write_s(kind).unwrap();
            data.write_i(id).unwrap();
            let packets = out.0.into_inner();
            data.write_b(packets.len() as u8).unwrap();
            for packet in packets {
                data.write_b(packet.len() as u8).unwrap();
                data.extend(packet);
            }
            let u = w.enemies.remove(&id).unwrap().1;
            let held = u.payloads.last();
            let nested = match held {
                Some(CarriedPayload::Build(b)) => tag(b.tile.payload.as_deref()),
                _ => 0,
            };
            let field = w.tiles.get(&CELL).map_or(-1, |b| tag(b.payload.as_deref()));
            data.write_s(tag(held)).unwrap();
            data.write_s(nested).unwrap();
            data.write_s(field).unwrap();
            let mut body = vec![];
            if let Some(item) = held {
                crate::network::units::controller::write_carried_payload(&mut body, item).unwrap();
            }
            data.write_i(body.len() as i32).unwrap();
            data.extend(body);
            lifted += i32::from(field == -1);
            inner += i32::from(held.is_some() && field != -1);
            w.unregister_unit_group(id);
            w.unit_orders.remove(&id);
        }
    }
    assert_eq!((lifted, inner), (110, 304));
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join("logic-building-take.bin"),
            data,
        )
        .unwrap();
    }
}
