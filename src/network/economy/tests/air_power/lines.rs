//! A building holder supplies a position, not the power graph of a
//! flying carrier. Each embedded machine executes at its holder's turn.
mod barrels;
use super::*;
use crate::network::{
    buildings::{
        base::set_liquid, block_footprint, cargo, conveyor, duct, payload_conveyor, payload_loader,
        payload_production::fresh_build, payload_source, turret,
    },
    economy::{
        building_center, initialize_received_unit_payload, inventory_count, stored_liquid_amount,
    },
    outbound::NOOP,
    simulation::{
        simulate_payload_constructors, simulate_payload_conveyors, simulate_payload_deconstructors,
        simulate_payload_loaders, simulate_payload_mass_drivers,
    },
};
use std::collections::HashMap;
const HOME: i32 = (17 << 16) | 15;

fn trace(data: &mut Vec<u8>, host: i16, kind: i16, mode: u8) -> (usize, i32) {
    let mut w = erekir_test_world();
    w.floors.fill(33);
    w.core_position = -1;
    w.wave_rules.write().unit_payload_update = mode == 1;
    let mut t = erekir_tile(HOME, host, 0);
    t.health = block_health(host);
    t.occupied = block_footprint(&w, HOME, host).unwrap();
    t.generation = 1;
    t.enabled = mode != 2;
    let mut load = fresh_build(&w, 1, kind).unwrap();
    let CarriedPayload::Build(b) = &mut load else {
        unreachable!()
    };
    b.sync.clear();
    let q = &mut b.tile;
    match kind {
        181 | 308 => q.inventory = vec![(5, 6)],
        183 => q.inventory = vec![(4, 9), (5, 6)],
        193 => set_liquid(q, 1, 10.),
        257 => {
            assert_eq!(conveyor::set_stack(q, 0, 2), 2);
        }
        259 => {
            assert_eq!(cargo::stack(q, 0, 4), 4);
            q.stack_link = SITE;
            q.stack_cooldown = 0.85;
        }
        274 => assert!(duct::insert(q, 0, 0)),
        349 => {
            while turret::insert(q, 0) {}
            spawn_unit_world(&w, 0, 2, 218., 154., 0.).unwrap();
        }
        _ => {}
    }
    if matches!(kind, 183 | 193) {
        q.power_stored = 1.;
    }
    if matches!(host, 408 | 409) {
        assert!(payload_loader::accepts(host, &load), "loader {host}/{kind}");
    }
    if host == 408 && mode == 1 {
        t.inventory = vec![(if kind == 349 { 0 } else { 5 }, 12)];
    }
    let feeding = matches!(host, 404 | 405 | 417);
    t.payload = Some(Box::new(load));
    if host <= 401 {
        payload_conveyor::receive(&mut t, None, 0.);
    } else {
        let (x, y) = building_center(HOME, host);
        initialize_received_unit_payload(&mut t, if feeding { 72. } else { x }, y, 0.);
    }
    w.tiles.insert(HOME, t);
    w.game_state.extras.destruction.lock().rand.set_seed(1111);
    data.write_s(host).unwrap();
    data.write_s(kind).unwrap();
    data.write_b(mode).unwrap();
    let mut active = 0;
    let mut shots = 0;
    let power = HashMap::from([(HOME, 1.)]);
    let duration = if feeding { 8 } else { 144 };
    for tick in 1..=duration {
        let dt = [1., 0.5, 1.5, 0.75, 1.25][(tick - 1) % 5];
        *w.game_state.simulation_time.write() += dt;
        match host {
            398..=401 => simulate_payload_conveyors(&w, &NOOP, dt),
            402 | 403 => simulate_payload_mass_drivers(&w, &NOOP, dt, &power),
            404 | 405 => simulate_payload_deconstructors(&w, &NOOP, dt, &power),
            408 | 409 => simulate_payload_loaders(&w, &NOOP, dt, &power),
            406 | 407 => simulate_payload_constructors(&w, &NOOP, dt, &power),
            416 | 417 => payload_source::advance(&w, &NOOP, dt),
            _ => unreachable!(),
        };
        let outer = w.tiles.get(&HOME).unwrap();
        let p = outer
            .payload
            .as_deref()
            .unwrap_or_else(|| panic!("left {host} {kind} t={tick}"));
        let CarriedPayload::Build(b) = p else {
            unreachable!()
        };
        let q = &b.tile;
        let sample = q
            .modifiers
            .carried
            .map_or(q.modifiers.storage_efficiency, |c| c.efficiency);
        active += usize::from(sample[0] > 0);
        data.extend(sample);
        match kind {
            257 => data.write_f(q.conveyor_items[0].1).unwrap(),
            259 => data.write_f(q.stack_cooldown).unwrap(),
            274 => data.write_f(q.transport_progress).unwrap(),
            349 => {
                let control = q.turret.as_ref().unwrap();
                data.write_f(control.rotation).unwrap();
                data.write_f(q.production_progress).unwrap();
                shots = control.control.shots;
                data.write_i(shots).unwrap();
            }
            _ => {
                for item in 0..=6 {
                    data.write_i(inventory_count(&q.inventory, item)).unwrap();
                }
                data.write_f(stored_liquid_amount(q, 1)).unwrap();
            }
        }
        if matches!(host, 408 | 409) {
            for item in 0..=6 {
                data.write_i(inventory_count(&outer.inventory, item))
                    .unwrap();
            }
            data.write_f(stored_liquid_amount(&outer, 1)).unwrap();
        }
        if matches!(tick, 1 | 48 | 96) || tick == duration {
            empty::record(data, p);
        }
    }
    (active, shots)
}

#[test]
fn building_holders_update_live_cargo_on_the_empty_tile_without_a_unit_rule() {
    let mut data = Vec::new();
    let mut totals = [0; 2];
    for host in (398..=409).chain([416, 417]) {
        for kind in [181, 183, 193, 257, 259, 274, 308, 313, 345, 349] {
            if matches!(host, 408 | 409) && !matches!(kind, 181 | 183 | 193 | 308 | 345 | 349) {
                continue;
            }
            for mode in 0..3 {
                let (active, shots) = trace(&mut data, host, kind, mode);
                totals[0] += active;
                totals[1] += shots as usize;
            }
        }
    }
    assert_eq!(totals, [42_416, 214]);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("line-cargo.bin"), data).unwrap();
    }
}
