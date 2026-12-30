//! Pick up a pad on both sides of a landing reservation and of the
//! physical touchdown. Keep following the same module after its drop.
use super::*;
use crate::network::{
    economy::payload::{drop_last, flight, pickup_underneath},
    units::{spawn_unit_world, write_carried_payload},
};

const FROM: i32 = (14 << 16) | 14;
const TO: i32 = (26 << 16) | 24;
const PEER: i32 = (10 << 16) | 28;
const LAND: i32 = 405;

fn trace(data: &mut Vec<u8>, mode: u8, lift: i32, rival: bool, sandbox: bool) {
    let mut w = sector(false);
    w.floors.fill(33);
    w.core_position = -1;
    let events = Arrivals::default();
    let power = HashMap::new();
    if sandbox {
        *w.game_state.extras.campaign.lock() = Campaign::default();
        let mut rules = w.wave_rules.write();
        rules.details.sector = None;
        rules.infinite_resources = true;
    } else {
        let mut progress = w.game_state.extras.campaign.lock();
        progress.set_destination(WEST, LIVE).unwrap();
        progress
            .bases
            .get_mut(WEST)
            .unwrap()
            .freight
            .source(0, 0., 1.);
        progress.freight().unwrap().timers[0] = 1.;
    }
    pending::place(&w, FROM, 0, -4);
    if rival {
        pending::place(&w, PEER, 0, 107);
    }
    let id = spawn_unit_world(&w, 24, 1, 116., 116., 0.).unwrap();
    data.write_b(mode).unwrap();
    data.write_i(lift).unwrap();
    data.write_bool(rival).unwrap();
    data.write_bool(sandbox).unwrap();
    for tick in 1..=806 {
        campaign::advance(&w, 1.);
        w.wave_rules.write().unit_payload_update = mode == 1 || (mode == 2 && tick >= 178);
        if tick == lift {
            pickup_underneath(&w, id, false).expect("Oct lifts landing pad");
            let mut unit = w.enemies.get_mut(&id).unwrap();
            unit.x = 212.;
            unit.y = 196.;
        }
        if tick == LAND {
            let unit = w.enemies.get(&id).unwrap().clone();
            assert!(drop_last(&w, &unit)
                .expect("Oct releases landing pad")
                .placement
                .is_some());
            assert_eq!(w.tiles.get(&TO).unwrap().block, 428);
        }
        let held = (lift..LAND).contains(&tick);
        if held {
            flight::pilot(&w, &events, id, 1.);
        }
        landing::advance(&w, &events, 1., &power);
        let calls = events.0.take();
        data.write_i(calls.len() as i32).unwrap();
        for p in calls {
            data.write_i(p).unwrap();
        }
        if !sandbox {
            let progress = w.game_state.extras.campaign.lock();
            let f = &progress.bases[LIVE].freight;
            data.write_f(f.timers[0]).unwrap();
            for rate in f.rates(0) {
                data.write_f(rate).unwrap();
            }
        }
        if held {
            let mut wire = Vec::new();
            let unit = w.enemies.get(&id).unwrap();
            write_carried_payload(&mut wire, &unit.payloads[0]).unwrap();
            data.write_i(wire.len() as i32).unwrap();
            data.extend_from_slice(&wire);
        } else {
            record(data, &w, if tick < lift { FROM } else { TO }, tick);
        }
        if rival {
            record(data, &w, PEER, tick);
        }
        if matches!(tick, 1 | 2 | 3 | 180 | 402 | 404 | 405 | 600) {
            reload(&w);
            if held {
                let mut unit = w.enemies.get_mut(&id).unwrap();
                let json = serde_json::to_vec(&unit.payloads).unwrap();
                unit.payloads = serde_json::from_slice(&json).unwrap();
            }
        }
    }
    let mut copper = 0;
    let mut remaining = 0.;
    for pos in [TO, PEER] {
        if let Some(pad) = w.tiles.get(&pos) {
            assert!(pad.inventory.iter().all(|&(item, _)| item == 0));
            copper += crate::network::economy::inventory_total(&pad.inventory);
            remaining += crate::network::economy::stored_liquid_amount(&pad, 0);
        }
    }
    let pads = 1 + i32::from(rival);
    let deliveries = if sandbox { pads } else { 1 };
    assert_eq!(
        copper,
        100 * deliveries,
        "mode={mode} lift={lift} peer={rival} sandbox={sandbox}"
    );
    assert_eq!(remaining, (3000 * pads - 1500 * deliveries) as f32);
}

#[test]
fn oct_moves_a_landing_pad_across_a_reservation_and_touchdown() {
    let mut data = vec![];
    for mode in 0..3 {
        for lift in [1, 2, 3, 71, 137, 210] {
            for rival in [false, true] {
                trace(&mut data, mode, lift, rival, false);
            }
        }
    }
    // Outside campaign each pad is independent. Empty-tile callbacks
    // during flight cannot supply the passenger or the second pad.
    for mode in 0..3 {
        for lift in [1, 2, 71, 210] {
            trace(&mut data, mode, lift, true, true);
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(dir).join("pad-flight.bin"), data).unwrap();
    }
}
