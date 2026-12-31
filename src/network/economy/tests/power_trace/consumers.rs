//! Compare a live power request on the frames before and after input changes.
use super::*;
use crate::{
    game::{content::block_stats, production::recipe},
    network::{
        economy::{crafting::Craft, separation::Separator},
        simulation::frame,
    },
};

#[test]
fn demand_keeps_prior_ingredients_but_checks_current_output_space() {
    let mut data = Vec::new();
    let mut counts = [0; 3];
    for block in [182, 183, 189, 192, 193, 194, 195, 200] {
        let s = block_stats(block);
        let r = recipe(block).unwrap();
        let machine = at(19 + i32::from(s.size - 1) / 2);
        for charged in [false, true] {
            let w = erekir_test_world();
            w.wave_rules.write().can_game_over = false;
            place(&w, PANEL, 313, 1);
            place(&w, SMALL, 306, 2);
            place(&w, machine, block, 3);
            let initial = if charged { 0.05 } else { 0. };
            read_battery(&mut w.tiles.get_mut(&SMALL).unwrap(), initial);
            data.write_s(block).unwrap();
            data.write_i(machine).unwrap();
            data.write_f(initial).unwrap();
            for step in 0..180 {
                let phase = step % 30;
                let delta = [1., 2., 0.25, 0.75, 1., 1.5][step % 6];
                let enabled = !(21..=24).contains(&phase);
                let feed = (step > 0 && phase < 17) || phase > 22;
                let full = (9..=11).contains(&phase);
                data.write_f(delta).unwrap();
                data.write_bool(enabled).unwrap();
                {
                    let mut t = w.tiles.get_mut(&machine).unwrap();
                    t.enabled = enabled;
                    t.inventory.clear();
                    if block == 189 {
                        set_liquid(&mut t, 3, 0.);
                    }
                    t.liquid_inventory.clear();
                    t.stored_liquid = -1;
                    t.liquid_amount = 0.;
                    if feed {
                        t.inventory.clone_from(&r.items);
                        for &(id, rate) in &r.liquids {
                            set_liquid(
                                &mut t,
                                id,
                                rate * delta * (if phase == 4 { 0.5 } else { 1. }),
                            );
                        }
                    }
                    if full {
                        if let Some(&(item, _)) = r.products.first() {
                            t.inventory.push((item, s.item_capacity));
                        } else if matches!(block, 193 | 194) {
                            t.inventory.push((0, s.item_capacity));
                        }
                        for &(id, _, _) in &r.fluids {
                            set_liquid(&mut t, id, s.liquid_capacity);
                        }
                    }
                    data.write_b(t.inventory.len() as u8).unwrap();
                    for &(id, n) in &t.inventory {
                        data.write_s(id).unwrap();
                        data.write_i(n).unwrap();
                    }
                    data.write_b(t.liquid_inventory.len() as u8).unwrap();
                    for &(id, n) in &t.liquid_inventory {
                        data.write_s(id).unwrap();
                        data.write_f(n).unwrap();
                    }
                }
                w.game_state.simulation_time.advance(delta);
                let power = frame::update(&w, &NOOP, delta).power.unwrap();
                let t = w.tiles.get(&machine).unwrap().clone();
                let efficiency = if matches!(block, 193 | 194) {
                    Separator::from_tile(&t).efficiency
                } else {
                    Craft::get(&t).unwrap().efficiency
                };
                let admitted = t.modifiers.power_ready.unwrap();
                data.write_bool(admitted).unwrap();
                for n in [
                    efficiency,
                    power[&machine],
                    battery_status(&w.tiles.get(&SMALL).unwrap()),
                ] {
                    data.write_f(n).unwrap();
                }
                readings(&w, SMALL, &mut data);
                counts[0] += i32::from(admitted);
                counts[1] += i32::from(efficiency > 0.);
                counts[2] += i32::from(power[&machine] > 0. && power[&machine] < 1.);
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("consumer-turns.bin"), data).unwrap();
    }
    assert_eq!(counts, [2096, 1696, 853]);
}

#[test]
fn all_consumers_start_without_a_power_sample_and_resume_on_their_own_turn() {
    let mut bytes = vec![];
    let mut count = [0; 3];
    for block in 0..crate::game::content::BLOCK_COUNT as i16 {
        let stats = block_stats(block);
        if !stats.unbuffered_consumer {
            continue;
        }
        let w = erekir_test_world();
        w.wave_rules.write().can_game_over = false;
        let key = at(19 + i32::from(stats.size - 1) / 2);
        place(&w, PANEL, 313, 1);
        place(&w, SMALL, 306, 2);
        place(&w, key, block, 3);
        read_battery(&mut w.tiles.get_mut(&SMALL).unwrap(), 0.5);
        bytes.write_s(block).unwrap();
        for tick in 0..8 {
            w.tiles.get_mut(&key).unwrap().enabled = !(3..5).contains(&tick);
            w.game_state.simulation_time.advance(1.);
            let supply = frame::update(&w, &NOOP, 1.).power.unwrap()[&key];
            let output = w.game_state.extras.power_meter.read().values[&(SMALL, 2)].output;
            bytes
                .write_bool(w.tiles.get(&key).unwrap().modifiers.power_ready.unwrap())
                .unwrap();
            bytes.write_f(supply).unwrap();
            bytes
                .write_f(battery_status(&w.tiles.get(&SMALL).unwrap()))
                .unwrap();
            bytes.write_f(output).unwrap();
            count[0] += 1;
            count[1] += i32::from(supply > 0.);
            count[2] += i32::from(output > 0.);
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("cold-grid.bin"), bytes).unwrap();
    }
    assert_eq!(count, [824, 225, 111]);
}
