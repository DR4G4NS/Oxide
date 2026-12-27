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
            w.tiles.get_mut(&SMALL).unwrap().enabled = small_on;
            w.tiles.get_mut(&LARGE).unwrap().enabled = large_on;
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
            regen::advance(&w, &NOOP, dt, &power);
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
    use crate::network::economy::apply_power_diode_transfers;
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
            apply_power_diode_transfers(&w);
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
