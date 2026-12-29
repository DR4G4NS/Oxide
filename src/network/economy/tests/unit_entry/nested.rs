//! Removing a carrier calls PayloadComp.remove. An unsuccessful selection
//! or pickup must leave the carrier and everything in its hold intact.
use super::*;
use crate::network::{
    buildings::payload_production::fresh_build,
    units::{refresh_logic_control, test_session},
};

#[test]
fn boarding_a_loaded_carrier_releases_its_nested_hold_only_on_success() {
    let pos = (20 << 16) | 20;
    let mut data = vec![];
    let (mut entered, mut remaining) = (0, 0);
    for kind in [22, 23, 24, 52, 54, 58, 59, 60] {
        for mode in 0..8 {
            let blocked = mode % 2 == 1;
            let w = setup(417);
            let cargo = fresh_build(&w, 1, 216).unwrap();
            if blocked && mode < 6 {
                w.tiles.get_mut(&pos).unwrap().payload = Some(Box::new(cargo.clone()));
            }
            let id = spawn_unit_world(&w, kind, 1, 160., 160., 0.).unwrap();
            w.enemies.get_mut(&id).unwrap().payloads.push(cargo);
            let mut target = None;
            let success = match mode / 2 {
                0 => {
                    assert!(refresh_logic_control(&w, Some(id), 0, 1, true));
                    logic_enter(&w, id).is_some()
                }
                1 => {
                    let mut order = fresh_command_order(id, 5);
                    order.target_x = Some(160.);
                    order.target_y = Some(160.);
                    w.unit_orders.insert(id, order);
                    simulate_unit_payload_entries(&w, &NOOP, 1.)
                }
                2 => {
                    let mut p = test_session(1);
                    p.controlled_unit = ControlledUnit::Standard(id);
                    w.enemies.get_mut(&id).unwrap().authority =
                        UnitAuthority::Player { player_id: p.id };
                    let t = w.tiles.get(&pos).unwrap().clone();
                    embark(&w, &mut p, &t)
                }
                _ => {
                    w.enemies.get_mut(&id).unwrap().elevation = f32::from(blocked);
                    let carrier = spawn_unit_world(&w, 24, 1, 160., 160., 0.).unwrap();
                    target = Some(carrier);
                    logic_unit_pickup_unit(&w, carrier).is_some()
                }
            };
            assert_eq!(success, !w.enemies.contains_key(&id));
            let cargo = if success {
                let payload = if let Some(carrier) = target {
                    w.enemies.get(&carrier).unwrap().payloads[0].clone()
                } else {
                    *w.tiles.get(&pos).unwrap().payload.clone().unwrap()
                };
                let CarriedPayload::Unit(incoming) = payload else {
                    panic!()
                };
                assert_eq!(incoming.unit_type, kind);
                entered += 1;
                incoming.payloads
            } else {
                w.enemies.get(&id).unwrap().payloads.clone()
            };
            assert_eq!(
                cargo.len(),
                usize::from(!success),
                "kind={kind} mode={mode}"
            );
            remaining += cargo.len();
            data.write_s(kind).unwrap();
            data.write_b(mode).unwrap();
            data.write_bool(success).unwrap();
            data.write_b(cargo.len() as u8).unwrap();
        }
    }
    assert_eq!((entered, remaining), (30, 34));
    trace("nested-holds.bin", data);
}
