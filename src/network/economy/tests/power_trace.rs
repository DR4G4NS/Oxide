//! Compare graph quantities after real consumer updates. These fixtures run
//! through the depletion boundary and through fractional battery reloads.
use super::{erekir_test_world, erekir_tile};
use crate::{
    game::{building::REGEN, content::block_health},
    network::{
        buildings::{
            base::{battery_status, read_battery, set_liquid},
            construction::block_footprint,
            snapshot::encode_dynamic_tile_sync,
        },
        codec::{read_tcp_packet, Writes},
        economy::{effective_power_role, regen, update_power_network},
        outbound::NOOP,
        wire::encode_block_snapshot,
        world::DynamicWorld,
    },
};
use std::collections::HashMap;

const fn at(x: i32) -> i32 {
    (x << 16) | 20
}
const PANEL: i32 = at(17);
const SMALL: i32 = at(18);
const LARGE: i32 = at(19);
const TOWER: i32 = at(22);
const TARGET: i32 = at(26);

fn place(w: &DynamicWorld, key: i32, block: i16, generation: u64) {
    let mut t = erekir_tile(key, block, 0);
    t.health = block_health(block);
    t.occupied = block_footprint(w, key, block).unwrap();
    t.generation = generation;
    for cell in &t.occupied {
        w.tile_footprint.insert(*cell, key);
    }
    w.tiles.insert(key, t);
}

fn readings(w: &DynamicWorld, key: i32, data: &mut Vec<u8>) {
    use crate::logic::{LAccess, LObject, LVar, SensorValue, WorldView};
    let view = WorldView {
        world: w,
        processor_pos: 0,
        out: &NOOP,
    };
    let target = LVar::new_obj("node", LObject::Building(key));
    for field in [
        LAccess::PowerNetIn,
        LAccess::PowerNetOut,
        LAccess::PowerNetStored,
        LAccess::PowerNetCapacity,
        LAccess::TotalPower,
    ] {
        let SensorValue::Num(n) = view.sensor(&target, field) else {
            panic!("missing {field:?}")
        };
        data.write_f(n as f32).unwrap();
    }
}

fn snapshot(w: &DynamicWorld, key: i32, power: &HashMap<i32, f32>, data: &mut Vec<u8>) {
    let mut t = w.tiles.get(&key).unwrap().clone();
    let mut body = vec![];
    encode_dynamic_tile_sync(&mut body, &t, power, Some(w)).unwrap();
    let packet = encode_block_snapshot(w, &t, power).unwrap().unwrap();
    assert_eq!(&read_tcp_packet(packet.as_slice()).unwrap()[11..], body);
    data.write_s(body.len() as i16).unwrap();
    data.extend_from_slice(&body);
    t = serde_json::from_slice(&serde_json::to_vec(&t).unwrap()).unwrap();
    assert!(t.valid_building_data());
    w.tiles.insert(key, t);
}

#[test]
fn solar_and_projector_demand_share_partially_charged_banks_across_ticks() {
    let mut data = vec![];
    let mut counts = [0usize; 5];
    for case in 0..12usize {
        let w = erekir_test_world();
        *w.game_state.core_health.write() = 0.;
        for (i, (key, block)) in [
            (PANEL, 313),
            (SMALL, 306),
            (LARGE, 307),
            (TOWER, REGEN.block),
            (TARGET, 216),
        ]
        .into_iter()
        .enumerate()
        {
            place(&w, key, block, i as u64 + 1);
        }
        let small = [0., 0.082, 0.125, 1., 0.00461, 0.9][case % 6];
        let large = [0., 0.00125, 0.0305, 1., 0.0000035, 0.122][case % 6];
        for (key, level) in [(SMALL, small), (LARGE, large)] {
            read_battery(&mut w.tiles.get_mut(&key).unwrap(), level);
            data.write_f(level).unwrap();
        }
        let mut power = HashMap::from([(TOWER, 0.)]);
        for tick in 1..=960usize {
            let dt = if case < 6 {
                1.
            } else {
                [0.25, 0.5, 1.5, 1., 2.][tick % 5]
            };
            let work = (tick + case * 31) % 370;
            let on = !(75..=175).contains(&work);
            let damaged = !(215..=295).contains(&work);
            let liquid = work % 77 != 0;
            let boosted = case > 2 && (151..=204).contains(&work);
            let enabled = !(256..=303).contains(&work);
            let small_on = !(410..=468).contains(&tick);
            let large_on = !(340..=396).contains(&tick);
            data.write_f(dt).unwrap();
            for b in [on, damaged, liquid, boosted, enabled, small_on, large_on] {
                data.write_bool(b).unwrap();
            }
            w.tiles.get_mut(&PANEL).unwrap().enabled = on;
            // CheckGrid explicitly calls update() on the two batteries.
            for (key, enabled) in [(SMALL, small_on), (LARGE, large_on)] {
                let mut cell = w.tiles.get_mut(&key).unwrap();
                cell.enabled = enabled;
                crate::network::buildings::payload_production::sample_storage(&mut cell);
            }
            w.tiles.get_mut(&TARGET).unwrap().health =
                if damaged { 10. } else { block_health(216) };
            {
                let mut t = w.tiles.get_mut(&TOWER).unwrap();
                t.enabled = enabled;
                set_liquid(&mut t, REGEN.liquid, if liquid { 4. } else { 0. });
                if boosted {
                    t.modifiers.apply_boost(1.75, 4.);
                }
                t.modifiers.update(dt);
            }
            regen::advance(&w, dt, &power);
            let tower = w.tiles.get(&TOWER).unwrap().clone();
            let demand = effective_power_role(&w, &tower, dt).unwrap().demand
                * (dt * tower.modifiers.time_scale);
            power = update_power_network(&w, dt);
            counts[0] += 1;
            counts[1] += usize::from(demand > 0.);
            counts[2] += usize::from(power[&TOWER] > 0. && power[&TOWER] < 1.);
            counts[3] += usize::from(power[&TOWER] == 0.);
            let health = w.tiles.get(&TARGET).unwrap().health;
            for f in [demand, power[&TOWER], health] {
                data.write_f(f).unwrap();
            }
            for key in [PANEL, SMALL, LARGE, TOWER] {
                readings(&w, key, &mut data);
            }
            for key in [SMALL, LARGE] {
                let t = w.tiles.get(&key).unwrap().clone();
                data.write_f(battery_status(&t)).unwrap();
                data.write_f(t.power_stored).unwrap();
                if tick % 120 == 0 {
                    snapshot(&w, key, &power, &mut data);
                    counts[4] += 1;
                }
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_GRID_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("grid.bin"), data).unwrap();
    }
    assert_eq!(counts, [11520, 8628, 2116, 2852, 192]);
}

#[test]
fn chained_diodes_follow_placement_order_and_keep_disabled_buffers_isolated() {
    let mut data = vec![];
    let mut counts = [0usize; 3];
    for case in 0..12usize {
        let w = erekir_test_world();
        let cells = [5, 6, 9, 10, 13, 14];
        for (i, x) in cells.into_iter().enumerate() {
            place(&w, at(x), if i % 2 == 0 { 306 } else { 307 }, i as u64 + 1);
        }
        let reverse = case % 2 == 1;
        data.write_bool(reverse).unwrap();
        for (i, x) in [8, 12].into_iter().enumerate() {
            place(
                &w,
                at(x),
                305,
                10 + if reverse { 1 - i as u64 } else { i as u64 },
            );
        }
        for tick in 1..=480usize {
            let mut before = [0.; 6];
            for (i, x) in cells.into_iter().enumerate() {
                let mut cell = w.tiles.get_mut(&at(x)).unwrap();
                let enabled =
                    !(i % 2 == 0 && (30..=57).contains(&((tick + case * 5 + i * 7) % 87)));
                cell.enabled = enabled;
                crate::network::buildings::payload_production::sample_storage(&mut cell);
                data.write_bool(enabled).unwrap();
                let injected = if tick % 93 == 1 {
                    match (case + tick / 93) % 4 {
                        0 => [0.875, 0.99, 0.001, 0.043, 0., 0.][i],
                        1 => [0., 0., 0.029, 0.127, 0.64, 0.931][i],
                        2 => [1., 0.999, 0.4, 0.3, 0.8123, 0.7777][i],
                        _ => [0.006, 0.004, 0.5, 0.8, 0.123, 0.123][i],
                    }
                } else {
                    -1.
                };
                data.write_f(injected).unwrap();
                if injected >= 0. {
                    read_battery(&mut cell, injected);
                }
                before[i] = battery_status(&cell);
            }
            for (i, x) in [8, 12].into_iter().enumerate() {
                let mut diode = w.tiles.get_mut(&at(x)).unwrap();
                diode.rotation = if (case / 2 + tick / 64 + i * (case / 4)) % 2 == 0 {
                    0
                } else {
                    2
                };
                diode.enabled = !(13..=34).contains(&((tick + i * 17) % 131));
                data.write_b(diode.rotation).unwrap();
                data.write_bool(diode.enabled).unwrap();
            }
            update_power_network(&w, 1.);
            counts[0] += 1;
            for (i, x) in cells.into_iter().enumerate() {
                let cell = w.tiles.get(&at(x)).unwrap().clone();
                let level = battery_status(&cell);
                if !cell.enabled {
                    assert_eq!(level, before[i]);
                }
                counts[1] += usize::from(level != before[i]);
                data.write_f(level).unwrap();
                data.write_f(cell.power_stored).unwrap();
                readings(&w, at(x), &mut data);
                if tick % 120 == 0 {
                    snapshot(&w, at(x), &HashMap::new(), &mut data);
                    counts[2] += 1;
                }
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_GRID_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("diodes.bin"), data).unwrap();
    }
    assert_eq!(counts, [5760, 14227, 288]);
}

#[test]
fn all_power_modules_measure_consumer_admission_and_partial_supply() {
    use crate::{
        game::content::{block_stats, BLOCK_COUNT},
        network::economy::power_role,
    };
    let mut data = Vec::new();
    let mut counts = [0; 3];
    let key = at(20);
    for block in 0..BLOCK_COUNT as i16 {
        let s = block_stats(block);
        if !s.has_power {
            continue;
        }
        counts[0] += 1;
        data.write_s(block).unwrap();
        let role = power_role(block).unwrap();
        data.write_f(role.demand).unwrap();
        data.write_f(role.production).unwrap();
        data.write_f(role.battery_capacity).unwrap();
        if !s.unbuffered_consumer {
            continue;
        }
        counts[1] += 1;
        for mode in 0..16 {
            let w = erekir_test_world();
            let panel = at(20 + i32::from(s.size) / 2 + 1);
            place(&w, panel, 313, 1);
            place(&w, key, block, 2);
            let dt = [0.75, 1., 2.][mode % 3];
            let n = [
                0, 1, 20, 0, 100, 0, 50, 0, 50, 1, 0, 100, 9000, 9000, 50, 1000,
            ][mode];
            let fluid = [
                0., 0., 0., 2., 2., 0.0002, 0.0002, 100., 100., 0.002, 0., 100., 100., 50., 2e-9,
                1e-8,
            ][mode];
            let boosted = (6..10).contains(&mode) && s.can_overdrive;
            let t = {
                let mut t = w.tiles.get_mut(&key).unwrap();
                t.enabled = !(10..12).contains(&mode);
                if s.has_items && n > 0 {
                    for id in (0..22).filter(|id| mode < 13 || s.item_filter & (1 << id) != 0) {
                        t.inventory.push((id, n));
                    }
                }
                if s.has_liquids && fluid > 0. {
                    for id in (0..11).filter(|id| mode < 13 || s.liquid_filter & (1 << id) != 0) {
                        set_liquid(&mut t, id, fluid);
                    }
                }
                if boosted {
                    t.modifiers.apply_boost(1.75, 4.);
                }
                t.modifiers.update(dt);
                t.clone()
            };
            data.write_f(dt).unwrap();
            data.write_i(n).unwrap();
            data.write_f(fluid).unwrap();
            data.write_bool(boosted).unwrap();
            data.write_bool(t.enabled).unwrap();
            let role = effective_power_role(&w, &t, dt).unwrap();
            let demand = role.demand * (dt * t.modifiers.time_scale);
            let supplied = update_power_network(&w, dt)[&key];
            assert!(role.inputs_ready || demand == 0.);
            assert!((0. ..=1.).contains(&supplied));
            data.write_bool(role.inputs_ready).unwrap();
            data.write_f(demand).unwrap();
            data.write_f(supplied).unwrap();
            counts[2] += 1;
        }
    }
    assert_eq!(counts, [129, 103, 1648]);
    if let Some(dir) = std::env::var_os("OXIDE_GRID_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("demand.bin"), data).unwrap();
    }
}

mod turns;

mod consumers;
mod links;
mod order;
