//! Probe the whole-building pickup catalog on a carrier's empty tile.
use super::*;
use crate::{game::content::block_placement, network::buildings::payload_production::fresh_build};

pub(super) fn record(data: &mut Vec<u8>, b: &CarriedPayload) {
    let mut wire = vec![];
    write_carried_payload(&mut wire, b).unwrap();
    data.write_i(wire.len() as i32).unwrap();
    data.extend(wire);
}

#[test]
fn every_empty_carried_building_uses_its_own_consumption_and_flight_cycle() {
    let mut data = vec![];
    let mut counts = [0; 3];
    for id in 0..447 {
        let stats = block_stats(id);
        if !stats.has_building || !block_placement(id).can_pick_up || stats.size > 6 {
            continue;
        }
        for mode in 0..=2 {
            if mode != 0 && stats.size >= 6 {
                continue;
            }
            let mut w = erekir_test_world();
            w.floors.fill(33);
            let mut hold =
                vec![fresh_build(&w, 1, id).unwrap_or_else(|| panic!("missing building {id}"))];
            if mode > 0 {
                hold.push(build(410, 0, 0));
            }
            data.write_s(id).unwrap();
            data.write_b(mode).unwrap();
            record(&mut data, &hold[0]);
            counts[0] += 1;
            for tick in 0..24 {
                let dt = [1., 0.75, 1.25, 1.5, 0.5][tick % 5];
                *w.game_state.simulation_time.write() += dt;
                w.wave_rules.write().unit_payload_update = mode != 2 || tick >= 6;
                let CarriedPayload::Build(b) = &mut hold[0] else {
                    unreachable!()
                };
                if mode == 2 && matches!(tick, 6 | 12) {
                    b.tile.enabled = tick == 12;
                    b.sync.clear();
                }
                flight::advance_hold(&w, &mut hold, (100., 100., 0.), dt);
                let CarriedPayload::Build(b) = &hold[0] else {
                    unreachable!()
                };
                let t = &b.tile;
                let carried = t.modifiers.carried.unwrap_or_default();
                let power = if stats.buffered_power {
                    battery_status(t)
                } else {
                    t.power_stored
                };
                data.write_f(power).unwrap();
                data.write_bool(carried.power_ready).unwrap();
                data.extend(carried.efficiency);
                counts[1] += 1;
                if matches!(tick, 0 | 1 | 6 | 12 | 23) {
                    record(&mut data, &hold[0]);
                    counts[2] += 1;
                }
            }
        }
    }
    assert_eq!(counts, [709, 17016, 3545]);
    if let Some(dir) = std::env::var_os("OXIDE_AIR_POWER_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("air-catalog.bin"), data).unwrap();
    }
}
