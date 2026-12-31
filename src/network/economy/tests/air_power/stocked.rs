//! Every portable recipe. Include optional liquids, uneven input
//! availability and full tanks without connecting to the ground grid.
use super::*;
use crate::{
    game::{content::block_placement, production::recipe},
    network::{
        buildings::{base::set_liquid, payload_production::fresh_build},
        economy::{inventory_count, stored_liquid_amount},
    },
};

#[test]
fn stocked_buildings_follow_carrier_power_liquids_and_optional_inputs() {
    let mut data = vec![];
    let mut counts = [0; 4];
    for id in 0..447 {
        let Some(r) = recipe(id) else { continue };
        let stats = block_stats(id);
        if !block_placement(id).can_pick_up || stats.size > 5 {
            continue;
        }
        for mode in 0..3 {
            let mut w = erekir_test_world();
            w.floors.fill(33);
            w.wave_rules.write().unit_payload_update = true;
            w.game_state.extras.destruction.lock().rand.set_seed(1111);
            let mut hold = vec![fresh_build(&w, 1, id).unwrap()];
            if mode != 0 {
                hold.push(fresh_build(&w, 1, 410).unwrap());
            }
            let CarriedPayload::Build(b) = &mut hold[0] else {
                unreachable!()
            };
            let t = &mut b.tile;
            b.sync.clear();
            t.inventory = r
                .items
                .iter()
                .map(|&(item, n)| (item, (3 * n).min(stats.item_capacity)))
                .collect();
            if matches!(id, 308 | 310) {
                t.inventory = vec![(5, 6)];
            }
            if id == 312 {
                t.inventory = vec![(7, 4)];
            }
            for &(liquid, amount) in &r.liquids {
                let full = stats.liquid_capacity.min(amount * 220. + 0.01);
                set_liquid(t, liquid, if mode == 2 { full * 0.375 } else { full });
            }
            if mode != 2 {
                for &(liquid, rate) in &r.optional {
                    set_liquid(t, liquid, stats.liquid_capacity.min(rate * 120.));
                }
            }
            data.write_s(id).unwrap();
            data.write_b(mode).unwrap();
            empty::record(&mut data, &hold[0]);
            counts[0] += 1;
            for tick in 1..=240 {
                let dt = [1., 0.5, 1.5, 0.75, 1.25][(tick - 1) % 5];
                *w.game_state.simulation_time.write() += dt;
                let CarriedPayload::Build(b) = &mut hold[0] else {
                    unreachable!()
                };
                b.tile.enabled = mode != 2 || !(31..=65).contains(&tick);
                flight::advance_hold(&w, &mut hold, (120., 100., 0.), dt);
                let CarriedPayload::Build(b) = &hold[0] else {
                    unreachable!()
                };
                assert_eq!(b.tile.block, id, "lost {id} mode {mode} tick {tick}");
                let t = &b.tile;
                let sample = t.modifiers.carried.unwrap_or_default();
                data.write_f(t.power_stored).unwrap();
                data.write_bool(sample.power_ready).unwrap();
                data.extend(sample.efficiency);
                for item in 0..22 {
                    data.write_i(inventory_count(&t.inventory, item)).unwrap();
                }
                for liquid in 0..11 {
                    data.write_f(stored_liquid_amount(t, liquid)).unwrap();
                }
                counts[1] += 1;
                if sample.efficiency[0] > 0 {
                    counts[2] += 1;
                }
                if matches!(tick, 1 | 60 | 120 | 240) {
                    empty::record(&mut data, &hold[0]);
                    counts[3] += 1;
                }
            }
        }
    }
    assert_eq!(counts, [195, 46800, 19940, 780]);
    if let Some(dir) = std::env::var_os("OXIDE_AIR_POWER_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("industry-flight.bin"), data).unwrap();
    }
}
