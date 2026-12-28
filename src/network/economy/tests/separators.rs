use super::{erekir_test_world, erekir_tile, write_production_sensors};
use crate::{
    engine::save_io::{
        apply_msav_building_tail_revision as load, write_msav_building_chunk_for_version,
    },
    network::{
        buildings::{construction::block_footprint, snapshot::encode_dynamic_tile_sync},
        codec::{read_tcp_packet, Writes},
        economy::{
            accept_liquid, accept_logistics_item, inventory_count, inventory_remove,
            separation::Separator, simulate_separators, stored_liquid_amount,
        },
        wire::encode_block_snapshot,
        world::DynamicTile,
    },
};
use std::collections::HashMap;
#[test]
fn separator_material_sequence_tracks_tile_seed_block_snapshots_and_save_versions() {
    let mut trace = vec![];
    let mut counts = [0; 4];
    let mut outputs = 0;
    for block in [193, 194] {
        for n in 0..10 {
            counts[0] += 1;
            let w = erekir_test_world();
            let sector = "serpulo-170";
            if n >= 5 {
                crate::network::simulation::campaign::test_base(&w, sector);
            }
            trace.write_bool(n >= 5).unwrap();
            let key = ((4 + n * 2) << 16) | (8 + (n * 7) % 18);
            let mut t = erekir_tile(key, block, 0);
            t.occupied = block_footprint(&w, key, block).unwrap();
            let seed = Separator::from_tile(&t).seed;
            let mut raw = vec![0; 8];
            load(&mut t, &raw, 0).unwrap();
            assert_eq!(Separator::from_tile(&t).seed, seed);
            assert!(load(&mut t, &raw, 1).is_err());
            if n == 9 {
                raw.write_i(i32::MAX - 1).unwrap();
                load(&mut t, &raw, 1).unwrap();
            }
            trace.write_s(block).unwrap();
            trace.write_i(key).unwrap();
            trace.write_i(seed).unwrap();
            trace.write_bool(n == 9).unwrap();
            w.tiles.insert(key, t);
            let mut production = super::campaign::Production::start(&w);
            for tick in 1..=1080 {
                counts[1] += 1;
                let dt = if n == 0 {
                    1.
                } else {
                    match tick % 9 {
                        1 => 0.25,
                        2 => 2.,
                        _ => 1.,
                    }
                };
                let status = if n == 0 {
                    1.
                } else {
                    match tick % 113 {
                        22..=31 => 0.,
                        45..=60 => 0.47,
                        _ => 1.,
                    }
                };
                let enabled = !(375..=421).contains(&tick);
                let boost = n >= 3 && (98..=112).contains(&(tick % 129));
                let cheat = n % 2 == 0 && (762..=870).contains(&tick);
                let drain = if n != 1 && tick % 73 == 0 {
                    3
                } else if tick == 912 {
                    20
                } else {
                    0
                };
                let supply = block == 194 && tick % 111 == 1;
                let offer = match tick {
                    1 => 0.05,
                    7 => 22.,
                    260 | 540 | 910 => 90.,
                    _ => 0.,
                };
                trace.write_f(dt).unwrap();
                trace.write_f(status).unwrap();
                for flag in [enabled, boost, cheat, supply] {
                    trace.write_bool(flag).unwrap();
                }
                trace.write_i(drain).unwrap();
                trace.write_f(offer).unwrap();
                w.wave_rules.write().team_rules.entry(1).or_default().cheat = cheat;
                {
                    let mut live = w.tiles.get_mut(&key).unwrap();
                    live.enabled = enabled;
                    if boost {
                        live.modifiers.apply_boost(1.5, 3.);
                    }
                    live.modifiers.update(dt);
                    for id in 0..8 {
                        let amount = inventory_count(&live.inventory, id).min(drain);
                        if amount > 0 {
                            inventory_remove(&mut live.inventory, id, amount);
                        }
                    }
                }
                if supply {
                    let number = (0..14)
                        .filter(|_| accept_logistics_item(&w, key, 8))
                        .count();
                    trace.write_i(number as i32).unwrap();
                }
                let accepted = accept_liquid(&w, key, 1, offer);
                trace.write_f(accepted).unwrap();
                let power = HashMap::from([(key, status)]);
                let prev = Separator::from_tile(&w.tiles.get(&key).unwrap()).seed;
                simulate_separators(&w, dt, &power);
                let mut current = w.tiles.get(&key).unwrap().clone();
                let next = Separator::from_tile(&current);
                if next.seed != prev {
                    assert_eq!(next.seed, prev.wrapping_add(1));
                    outputs += 1;
                }
                assert!(stored_liquid_amount(&current, 1) >= 0.);
                if n >= 5 {
                    let progress = w.game_state.extras.campaign.lock();
                    let f = &progress.bases[sector].freight;
                    for i in 0..22 {
                        trace.write_i(f.production_delta(i)).unwrap();
                    }
                }
                write_production_sensors(&w, key, true, &mut trace);
                let mut body = vec![];
                encode_dynamic_tile_sync(&mut body, &current, &power, Some(&w)).unwrap();
                trace.write_s(body.len() as i16).unwrap();
                trace.extend_from_slice(&body);
                if tick % 120 == 0 {
                    counts[2] += 1;
                    let packet = encode_block_snapshot(&w, &current, &power)
                        .unwrap()
                        .unwrap();
                    assert_eq!(&read_tcp_packet(packet.as_slice()).unwrap()[11..], body);
                    let chunk = write_msav_building_chunk_for_version(&current, 13).unwrap();
                    assert_eq!(&chunk[5..], body);
                    assert_eq!(chunk[4], 1);
                    current = serde_json::from_slice::<DynamicTile>(
                        &serde_json::to_vec(&current).unwrap(),
                    )
                    .unwrap();
                    assert!(current.valid_building_data());
                    if tick % 480 == 0 {
                        counts[3] += 1;
                        let tail = &body[body.len() - 12..];
                        current.building_data = None;
                        load(&mut current, tail, 1).unwrap();
                        assert_eq!(Separator::from_tile(&current).seed, next.seed);
                    }
                    w.tiles.insert(key, current);
                }
                production.record(&w, &mut trace);
            }
        }
    }
    assert_eq!(counts, [20, 21600, 180, 40]);
    assert_eq!(outputs, 817);
    if let Ok(dir) = std::env::var("OXIDE_SEPARATOR_FIXTURES") {
        std::fs::write(format!("{dir}/separators.bin"), trace).unwrap();
    }
}

#[test]
fn carried_separator_only_gets_its_new_seed_when_placed() {
    use crate::network::{
        buildings::{payload_production::fresh_build, placement::attach_building_to_world},
        world::CarriedPayload,
    };
    for id in [193, 194] {
        let w = erekir_test_world();
        let Some(CarriedPayload::Build(mut payload)) = fresh_build(&w, 1, id) else {
            panic!("expected a separator payload")
        };
        assert_eq!(Separator::from_tile(&payload.tile).seed, 0);
        assert_eq!(&payload.sync[payload.sync.len() - 12..], &[0; 12]);
        let old = [
            0.625f32.to_be_bytes(),
            0.75f32.to_be_bytes(),
            (-42i32).to_be_bytes(),
        ]
        .concat();
        load(&mut payload.tile, &old, 1).unwrap();
        let key = (15 << 16) | 14;
        let seed = Separator::from_tile(&erekir_tile(key, id, 0)).seed;
        attach_building_to_world(&w, payload.tile, key).unwrap();
        let s = Separator::from_tile(&w.tiles.get(&key).unwrap());
        assert_eq!((s.progress, s.warmup, s.seed), (0.625, 0.75, seed));
    }
}
