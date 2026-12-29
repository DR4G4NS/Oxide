use super::{ducts::record, erekir_test_world, erekir_tile, sorter_config};
use crate::{
    engine::save_io::apply_msav_building_tail_revision,
    network::{
        buildings::{block_footprint, landing},
        codec::{read_tcp_packet, Writes},
        economy::{
            accept_liquid, accept_logistics_item, inventory_total, liquid_can_output,
            should_consume_power,
        },
        outbound::FrameEmit,
        protocol::LANDING_PAD_LANDED_PACKET_ID,
    },
};
use std::{cell::Cell, collections::HashMap};

const A: i32 = (6 << 16) | 8;
const B: i32 = (15 << 16) | 8;
const C: i32 = (24 << 16) | 8;
const PORT: i32 = (27 << 16) | 8;

#[derive(Default)]
struct Arrivals(Cell<usize>);
impl FrameEmit for Arrivals {
    fn broadcast(&self, frame: Vec<u8>) {
        let body = read_tcp_packet(frame.as_slice()).unwrap();
        assert_eq!(body[0], LANDING_PAD_LANDED_PACKET_ID);
        assert_eq!(body[1..], C.to_be_bytes());
        self.0.set(self.0.get() + 1);
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        panic!("landing RPC should be global")
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {
        unreachable!()
    }
}

fn run(data: &mut Vec<u8>, fractional: bool) {
    let world = erekir_test_world();
    let events = Arrivals::default();
    for (p, block) in [(A, 426), (B, 427), (C, 428), (PORT, 266)] {
        let mut t = erekir_tile(p, block, 0);
        t.occupied = block_footprint(&world, p, block).unwrap();
        if block == 428 {
            let mut bytes = vec![];
            bytes.write_s(-1).unwrap();
            bytes.write_i(147).unwrap();
            bytes.write_f(0.).unwrap();
            apply_msav_building_tail_revision(&mut t, &bytes, 0).unwrap();
        }
        world.tiles.insert(p, t);
        data.write_i(p).unwrap();
    }
    assert!(!liquid_can_output(427, 2));
    assert!(!liquid_can_output(428, 0));
    for (p, liquid) in [(B, 0), (C, 2)] {
        assert_eq!(accept_liquid(&world, p, liquid, 5.), 0.);
    }
    assert!(!accept_logistics_item(&world, C, 1));
    let mut exports = [0; 2];
    let mut received = 0;
    for tick in 1..=4320i32 {
        let dt = if fractional {
            [0.5, 1.75, 1., 2., 0.75][(tick % 5) as usize]
        } else {
            1.
        };
        let blocked = tick % 308 >= 211;
        *world.game_state.simulation_time.write() += dt;
        data.write_f(dt).unwrap();
        data.write_bool(blocked).unwrap();
        {
            let mut port = world.tiles.get_mut(&PORT).unwrap();
            port.stored_item = if blocked { 20 } else { -1 };
            port.stored_amount = i32::from(blocked);
        }
        let mut power = HashMap::new();
        for (i, p) in [A, B, C].into_iter().enumerate() {
            let phase = tick + i as i32 * 19;
            let on = !fractional || phase % 190 >= 30;
            let level = if !fractional {
                1.
            } else {
                match phase % 311 {
                    0..=17 => 0.,
                    18..=100 => 0.375,
                    _ => 1.,
                }
            };
            let boost = fractional && p != C && phase % 184 < 78;
            let mut t = world.tiles.get_mut(&p).unwrap();
            t.power_stored = level;
            t.enabled = on;
            power.insert(p, level);
            if boost {
                t.modifiers.apply_boost(1.5, 2.);
            }
            t.modifiers.update(dt);
            drop(t);
            data.write_bool(on).unwrap();
            data.write_f(level).unwrap();
            data.write_bool(boost).unwrap();
        }
        let selected = match tick % 987 {
            0..=23 => -1,
            24..=80 => 1,
            81..=520 => 3,
            _ => 6,
        };
        world.tiles.get_mut(&C).unwrap().config = if selected < 0 {
            vec![0]
        } else {
            sorter_config(selected)
        };
        data.write_s(selected).unwrap();
        for (p, liquid, n) in [
            (B, 2, if tick % 271 < 5 { 9.55 } else { 0. }),
            (
                C,
                0,
                if tick == 1 {
                    1499.5
                } else if tick % 28 == 0 {
                    170.5
                } else {
                    0.
                },
            ),
        ] {
            data.write_f(n).unwrap();
            let amount = if n > 0. {
                accept_liquid(&world, p, liquid, n)
            } else {
                0.
            };
            data.write_f(amount).unwrap();
        }
        let mut before = [0; 2];
        for (i, p) in [A, B].into_iter().enumerate() {
            // Accumulate a charge before delivering the very first item.
            let item = if p == A {
                (tick % 7) as i16
            } else if tick % 9 == 1 {
                1
            } else {
                4
            };
            let add = (p == A && tick >= 1270 || p == B && tick >= 700)
                && accept_logistics_item(&world, p, item);
            data.write_s(item).unwrap();
            data.write_bool(add).unwrap();
            let tile = world.tiles.get(&p).unwrap().clone();
            before[i] = inventory_total(&tile.inventory);
            data.write_bool(should_consume_power(&world, &tile))
                .unwrap();
        }
        let arrivals = events.0.get();
        landing::advance(&world, &events, dt, &power);
        data.write_bool(events.0.get() > arrivals).unwrap();
        let sent = world.tiles.get(&PORT).unwrap().stored_item;
        if (0..20).contains(&sent) {
            received += 1;
        }
        data.write_s(sent).unwrap();
        for (i, p) in [A, B, C].into_iter().enumerate() {
            let t = world.tiles.get(&p).unwrap().clone();
            if i < 2 {
                let diff = before[i] - inventory_total(&t.inventory);
                assert!(matches!(diff, 0 | 100));
                exports[i] += diff / 100;
                data.write_f(landing::progress(&t)).unwrap();
                data.write_bool(super::super::strategic::active(&world, &t))
                    .unwrap();
            }
            record(data, &world, p, tick);
            if tick % 127 == 0 {
                let saved = serde_json::to_vec(&t).unwrap();
                world
                    .tiles
                    .insert(p, serde_json::from_slice(&saved).unwrap());
            }
            if tick % 201 == 0 {
                let mut raw = vec![];
                if p == C {
                    landing::write(&mut raw, &t).unwrap();
                } else {
                    raw.write_f(t.production_progress).unwrap();
                }
                let mut loaded = erekir_tile(p, t.block, 0);
                apply_msav_building_tail_revision(&mut loaded, &raw, 1).unwrap();
                if p == C {
                    let mut roundtrip = vec![];
                    landing::write(&mut roundtrip, &loaded).unwrap();
                    assert_eq!(roundtrip, raw);
                } else {
                    assert_eq!(loaded.production_progress, t.production_progress);
                }
            }
        }
    }
    assert!(exports.iter().all(|n| *n > 0), "{exports:?}");
    assert!(
        received >= 400 && events.0.get() >= 4,
        "{received} {}",
        events.0.get()
    );
    eprintln!(
        "exports {exports:?}, {received} delivered, {} calls",
        events.0.get()
    );
}

#[test]
fn launch_pads_and_landing_pads_run_independent_supply_and_cooldown_cycles() {
    let mut data = vec![];
    for fractional in [false, true] {
        run(&mut data, fractional);
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(dir).join("pads.bin"), data).unwrap();
    }
}

#[test]
fn partially_powered_pads_expose_half_a_cycle_unless_charged_disabled_or_holding_stock() {
    use crate::network::{buildings::data::BuildingData, economy::strategic::active};
    let world = erekir_test_world();
    for block in [426, 427] {
        let mut pad = erekir_tile(A, block, 0);
        pad.building_data = Some(Box::new(BuildingData::LaunchEfficiency(0.5)));
        for time in [0., 14.75, 15., 29.75, 30., 45.] {
            *world.game_state.simulation_time.write() = time;
            assert_eq!(active(&world, &pad), time % 30. < 15.);
        }
        pad.inventory.push((0, 1));
        assert!(active(&world, &pad));
        pad.inventory.clear();
        pad.enabled = false;
        assert!(active(&world, &pad));
        pad.enabled = true;
        pad.production_progress = crate::game::building::pad(block).unwrap().duration;
        assert!(active(&world, &pad));
    }
}

#[test]
fn invalid_pad_tails_leave_the_last_valid_state_untouched() {
    let mut launch = erekir_tile(A, 426, 0);
    launch.production_progress = 634.;
    for bytes in [
        vec![0; 3],
        vec![0; 5],
        f32::NAN.to_be_bytes().to_vec(),
        (-0.5f32).to_be_bytes().to_vec(),
    ] {
        assert!(apply_msav_building_tail_revision(&mut launch, &bytes, 1).is_err());
    }
    assert_eq!(launch.production_progress, 634.);
    let mut t = erekir_tile(C, 428, 0);
    t.config = sorter_config(2);
    let mut body = vec![];
    landing::write(&mut body, &t).unwrap();
    for end in 1..body.len() {
        assert!(apply_msav_building_tail_revision(&mut t, &body[..end], 1).is_err());
    }
    body[12..16].copy_from_slice(&f32::NAN.to_be_bytes());
    assert!(apply_msav_building_tail_revision(&mut t, &body, 1).is_err());
    assert!(t.building_data.is_none());
    assert_eq!(t.config, sorter_config(2));
}
