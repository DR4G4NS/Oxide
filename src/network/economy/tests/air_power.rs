//! Follow the power modules between the ordinary payload sync records,
//! including a complete writeAll/readAll half-way through a delivery.
use super::{erekir_test_world, erekir_tile};
use crate::{
    engine::save_io::read_carried_payload,
    game::{
        building::CarriedConsumption,
        content::{block_health, block_stats},
    },
    network::{
        buildings::base::{battery_status, read_battery},
        codec::Writes,
        economy::payload::{flight, payload_capacity, payload_used},
        units::{spawn_unit_world, write_carried_payload},
        world::{CarriedBuildPayload, CarriedPayload},
    },
};

const SITE: i32 = (15 << 16) | 15;
fn build(block: i16, n: usize, mode: usize) -> CarriedPayload {
    let mut t = erekir_tile(SITE, block, 0);
    t.health = block_health(block);
    t.modifiers.carried = Some(CarriedConsumption::default());
    t.inventory = match block {
        181 => vec![(5, 10)],
        183 => vec![(4, 9), (5, 6)],
        185 => vec![(2, 9), (4, 9)],
        308 => vec![(5, 2)],
        312 => vec![(7, 1)],
        315 => vec![(7, 6)],
        316 => vec![(14, 4)],
        _ => vec![],
    };
    if matches!(block, 315 | 316) {
        let coolant = if mode == 1 {
            0.
        } else if block == 315 {
            7.
        } else {
            65.
        };
        crate::network::buildings::base::set_liquid(&mut t, 3, coolant);
    }
    if block_stats(block).buffered_power {
        read_battery(
            &mut t,
            match (mode + n) % 5 {
                0 => 0.,
                1 => 0.0011,
                2 => 0.013,
                3 => 0.99975,
                _ => 0.398,
            },
        );
    }
    if mode == 2 && n == 1 && block_stats(block).can_overdrive {
        t.modifiers.apply_boost(1.75, 85.25);
    }
    if mode == 3 && n == 0 {
        t.enabled = false;
    }
    CarriedPayload::Build(CarriedBuildPayload {
        version: block_stats(block).revision,
        tile: t,
        sync: Vec::new(),
    })
}

#[test]
fn carried_grids_isolate_charge_production_and_consumption_across_sync() {
    let mut data = Vec::new();
    let mut counts = [0usize; 5];
    let layouts: &[&[i16]] = &[
        &[313, 306, 183],
        &[314, 306, 306, 185],
        &[308, 183, 306],
        &[306, 183, 185],
        &[306, 307, 313, 313],
        &[410, 306, 183, 181],
        &[306, 308, 312, 183],
        &[313, 306, 411],
        &[306, 306, 183, 183, 313],
        &[306, 317, 185, 308],
        &[315, 306, 183],
        &[306, 315, 312],
        &[410, 316, 306],
        &[316, 307, 306],
        &[315, 316, 306],
        &[306, 315, 315, 183],
    ];
    for (scene, &blocks) in layouts.iter().enumerate() {
        for mode in 0..4 {
            let w = erekir_test_world();
            let mut same_position = erekir_tile(SITE, 306, 0);
            read_battery(&mut same_position, 0.731);
            w.tiles.insert(SITE, same_position);
            let id = spawn_unit_world(&w, 24, 1, 100., 100., 0.).unwrap();
            let mut hold = blocks
                .iter()
                .enumerate()
                .map(|(n, &b)| build(b, n, mode))
                .collect::<Vec<_>>();
            {
                let mut u = w.enemies.get_mut(&id).unwrap();
                u.payloads = hold.clone();
                assert!(
                    payload_used(&u) <= payload_capacity(24),
                    "oversize scene {scene}"
                );
            }
            counts[0] += 1;
            data.write_b(if scene < 10 {
                scene as u8
            } else {
                scene as u8 + 3
            })
            .unwrap();
            data.write_b(mode as u8).unwrap();
            data.write_b(blocks.len() as u8).unwrap();
            for &b in blocks {
                data.write_s(b).unwrap();
            }
            let mut last = 0.;
            for tick in 0..720 {
                let update = match mode {
                    0 => true,
                    1 => tick < 47,
                    2 => !(110..436).contains(&tick),
                    _ => tick > 90,
                };
                w.wave_rules.write().unit_payload_update = update;
                let dt = [1., 0.5, 1.5, 0.75, 1.25][(tick + mode) % 5];
                *w.game_state.simulation_time.write() += dt;
                flight::tick(&w, dt);
                hold.clone_from(&w.enemies.get(&id).unwrap().payloads);
                assert_eq!(hold.len(), blocks.len());
                let mut charge = 0.;
                for p in &mut hold {
                    let CarriedPayload::Build(b) = p else {
                        unreachable!()
                    };
                    let value = if block_stats(b.tile.block).buffered_power {
                        charge += b.tile.power_stored;
                        battery_status(&b.tile)
                    } else {
                        b.tile.power_stored
                    };
                    assert!(value.is_finite());
                    data.write_f(value).unwrap();
                    counts[1] += 1;
                    if matches!(tick, 0 | 1 | 89 | 110 | 359 | 360 | 436 | 719) {
                        let mut wire = Vec::new();
                        write_carried_payload(&mut wire, p).unwrap();
                        data.write_i(wire.len() as i32).unwrap();
                        data.extend_from_slice(&wire);
                        counts[2] += 1;
                        if mode == 2 && tick == 359 {
                            let mut cursor = std::io::Cursor::new(&wire);
                            *p = read_carried_payload(&mut cursor).unwrap().unwrap();
                            assert_eq!(cursor.position() as usize, wire.len());
                        }
                    }
                }
                if mode == 2 && tick == 359 {
                    w.enemies.get_mut(&id).unwrap().payloads.clone_from(&hold);
                }
                if tick > 0 {
                    counts[3] += usize::from(charge > last);
                    counts[4] += usize::from(charge < last);
                }
                last = charge;
            }
            assert_eq!(battery_status(&w.tiles.get(&SITE).unwrap()), 0.731);
        }
    }
    eprintln!("air power coverage {counts:?}");
    assert_eq!(counts[0], 64);
    assert!(counts[3] > 1000 && counts[4] > 1000);
    if let Some(dir) = std::env::var_os("OXIDE_AIR_POWER_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("air-power.bin"), data).unwrap();
    }
}
mod empty;
mod lines;
mod production;
mod recycling;
mod stocked;
