//! A broken polygonal barrier can keep its owner below zero shield for
//! hundreds of ticks. Both the deployed and the embarked owner survive.
use super::*;
use crate::{
    engine::msav_roundtrip::{load_msav_world, save_msav_world},
    game::abilities::barrier,
    network::{
        units::{carried_body, spawn_unit_world},
        wire::persistence::tile_tests::restarted,
        world::CarriedPayload,
    },
};
use std::{fs, path::PathBuf};

const TYPES: [i16; 3] = [7, 24, 66];

fn step(w: &DynamicWorld, ids: [i32; 3]) {
    for (id, kind) in ids.into_iter().zip(TYPES) {
        super::super::barriers::update(w, &NOOP, id, barrier(kind).unwrap(), &[], 1.);
    }
}

fn recovery(w: &DynamicWorld, ids: [i32; 3]) -> Vec<u8> {
    let mut out = Vec::new();
    assert_eq!(w.enemies.len(), 3);
    for t in 0..=560 {
        if t > 0 {
            step(w, ids);
        }
        for (id, kind) in ids.into_iter().zip(TYPES) {
            let u = w.enemies.get(&id).unwrap();
            assert_eq!(u.unit_type, kind);
            if t == 0 {
                assert!(u.shield < 0.);
            }
            if t == 560 {
                assert_eq!(u.shield > 0., kind != 66);
            }
            out.write_i(id).unwrap();
            out.write_f(u.shield).unwrap();
            if kind == 24 {
                let [CarriedPayload::Unit(passenger)] = &u.payloads[..] else {
                    panic!("lost quasar");
                };
                assert_eq!(passenger.unit_type, 7);
                assert_eq!(passenger.shield, -84.25);
                out.write_f(passenger.shield).unwrap();
            }
        }
    }
    out
}

#[test]
fn broken_unit_fields_survive_json_native_and_embarked_restarts() {
    let (mut w, _) = test_world();
    w.floors.fill(33);
    w.wave_rules.write().unit_cap = 100;
    let w = load_msav_world(&save_msav_world(&w).unwrap(), "field-arena").unwrap();
    let ids = TYPES
        .map(|kind| spawn_unit_world(&w, kind, 2, 56. + 2. * f32::from(kind), 96., 90.).unwrap());
    let mut quasar = carried_body(&w, 7, 2).unwrap();
    quasar.shield = -84.25;
    w.enemies
        .get_mut(&ids[1])
        .unwrap()
        .payloads
        .push(CarriedPayload::Unit(quasar));
    step(&w, ids);
    for id in ids {
        w.enemies.get_mut(&id).unwrap().shield = -37.5;
    }
    step(&w, ids);
    let source = save_msav_world(&w).unwrap();
    let json = restarted(&w, "broken force fields", &source);
    let after = save_msav_world(&json).unwrap();
    let native = load_msav_world(&source, "broken").unwrap();
    let expected = recovery(&w, ids);
    assert!(recovery(&json, ids) == expected);
    assert!(recovery(&native, ids) == expected);
    if let Some(dir) = std::env::var_os("OXIDE_FIELD_READBACK") {
        let data = fs::read(PathBuf::from(dir).join("field-official.msav")).unwrap();
        let readback = load_msav_world(&data, "official").unwrap();
        assert!(recovery(&readback, ids) == expected);
    }
    if let Some(dir) = std::env::var_os("OXIDE_FIELD_FIXTURES").map(PathBuf::from) {
        fs::write(dir.join("field.msav"), source).unwrap();
        fs::write(dir.join("field-json.msav"), after).unwrap();
        fs::write(dir.join("field.bin"), expected).unwrap();
    }
}
