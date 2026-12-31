//! A charged accelerator still holds its core materials. The extra
//! capacity only becomes available once the construction bar is full.
use super::*;
use crate::{
    engine::save_io::{read_carried_payload, write_msav_building_chunk_for_version},
    game::content::{block_health, block_requirements},
    network::{
        buildings::{activity, block_footprint, cargo::item_limit, placement::after_placement},
        economy::inventory_total,
        outbound::NOOP,
        world::CarriedPayload,
    },
};
use std::collections::HashMap;

const SITE: i32 = (12 << 16) | 13;
const MONITOR: i32 = (20 << 16) | 12;
const PROGRAM: &str = "getblock building pad 12 13
sensor rate pad @efficiency
sensor fraction pad @progress
sensor materials pad @totalItems
op strictEqual hidden fraction null
end";

fn checkpoint(bytes: &mut Vec<u8>, tile: &DynamicTile) {
    let chunk = write_msav_building_chunk_for_version(tile, 13).unwrap();
    bytes.extend_from_slice(&chunk);
    let mut framed = vec![1, 1];
    framed.write_s(tile.block).unwrap();
    framed.extend_from_slice(&chunk[4..]);
    let mut input = std::io::Cursor::new(framed.as_slice());
    let Some(CarriedPayload::Build(b)) = read_carried_payload(&mut input).unwrap() else {
        panic!("missing accelerator")
    };
    assert_eq!(input.position() as usize, framed.len());
    let saved = b.tile.into_world_tile();
    bytes.write_f(saved.production_progress).unwrap();
    bytes
        .write_f(saved.modifiers.base_efficiency.unwrap_or(0.))
        .unwrap();
    assert_eq!(saved.production_progress, tile.production_progress);
    // Revision zero omits the trailing float. The next payload follows
    // immediately and must remain untouched.
    framed[4] = 0;
    framed.truncate(framed.len() - 4);
    let next = framed.len();
    framed.extend_from_slice(&[0, 9, 8, 7]);
    let mut old = std::io::Cursor::new(framed.as_slice());
    let Some(CarriedPayload::Build(initial)) = read_carried_payload(&mut old).unwrap() else {
        panic!("missing old accelerator")
    };
    assert_eq!(old.position() as usize, next);
    assert_eq!(initial.tile.into_world_tile().production_progress, 0.);
    let encoded = serde_json::to_vec(tile).unwrap();
    let json: DynamicTile = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(json.production_progress, tile.production_progress);
    assert_eq!(json.modifiers, tile.modifiers);
    assert_eq!(json.inventory, tile.inventory);
}

#[test]
fn accelerator_builds_a_nucleus_and_preserves_fractional_progress() {
    let mut trace = Vec::new();
    trace.write_utf(PROGRAM).unwrap();
    let mut totals = [0; 5];
    for scenario in 0..16 {
        let w = logic_test_world("accelerator");
        let cheat = scenario >= 8;
        w.wave_rules.write().team_rules.entry(1).or_default().cheat = cheat;
        let early = scenario % 2 == 0;
        trace.write_bool(cheat).unwrap();
        trace.write_bool(early).unwrap();
        for (position, block) in [(SITE, 429), (MONITOR, 443)] {
            let config = if block == 443 {
                config(PROGRAM, &[])
            } else {
                vec![0]
            };
            let occupied = block_footprint(&w, position, block).unwrap();
            for &cell in &occupied {
                assert!(w.tile_footprint.insert(cell, position).is_none());
            }
            let generation = if (block == 443) == early { 1 } else { 2 };
            w.tiles.insert(
                position,
                DynamicTile {
                    position,
                    block,
                    occupied,
                    team: 1,
                    generation,
                    config: config.clone(),
                    health: block_health(block),
                    ..Default::default()
                },
            );
            after_placement(&w, position, &config);
        }
        let stock: Vec<_> = block_requirements(341)
            .iter()
            .map(|&(i, n)| (i as i16, n))
            .collect();
        let missing = (scenario / 2) % 4;
        for tick in 0..480 {
            let dt = if scenario & 2 == 0 {
                1.
            } else {
                [0.25, 1.5, 2., 0.75][tick % 4]
            };
            let supply = [1., 0.375, 0., 1., 0.875, 1.][(tick / 23 + scenario) % 6];
            let enabled = !(90..121).contains(&tick);
            let short = tick < 13 || (73..96).contains(&tick) || (347..392).contains(&tick);
            {
                let mut t = w.tiles.get_mut(&SITE).unwrap();
                t.enabled = enabled;
                t.power_stored = supply;
                t.inventory.clone_from(&stock);
                if short {
                    t.inventory[missing].1 -= 1;
                }
                if tick == 34 {
                    t.modifiers.time_scale = 0.5;
                    t.modifiers.remaining_ticks = 34.25;
                }
            }
            trace.write_f(dt).unwrap();
            trace.write_f(supply).unwrap();
            trace.write_bool(enabled).unwrap();
            trace
                .write_b(if short { missing as u8 } else { 255 })
                .unwrap();
            *w.game_state.simulation_time.write() += dt;
            activity::simulate_active_buildings(&w, &NOOP, dt, &HashMap::from([(SITE, supply)]));
            {
                let state = w.logic_executors.get(&MONITOR).unwrap();
                for name in ["rate", "fraction", "materials", "hidden"] {
                    trace.write_f(var_num(&state, name) as f32).unwrap();
                }
            }
            totals[4] +=
                i32::from(var_num(&w.logic_executors.get(&MONITOR).unwrap(), "hidden") > 0.);
            let tile = w.tiles.get(&SITE).unwrap().clone();
            trace
                .write_bool(tile.modifiers.power_ready.unwrap())
                .unwrap();
            trace
                .write_f(tile.modifiers.base_efficiency.unwrap_or(0.))
                .unwrap();
            trace.write_f(tile.production_progress).unwrap();
            trace.write_i(inventory_total(&tile.inventory)).unwrap();
            totals[0] += i32::from(tile.modifiers.base_efficiency.is_some_and(|v| v > 0.));
            totals[1] += i32::from(tile.production_progress >= 1.);
            for id in 0..22 {
                trace.write_i(item_limit(&w, &tile, id)).unwrap();
                totals[2] += 1;
            }
            if matches!(tick, 0 | 37 | 95 | 153 | 294 | 361 | 479) {
                checkpoint(&mut trace, &tile);
                totals[3] += 1;
            }
        }
    }
    assert_eq!(totals, [6029, 4708, 168960, 112, 7656]);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("accelerator.bin"), trace).unwrap();
    }
}

#[test]
fn damaged_accelerator_tail_cannot_replace_valid_progress() {
    use crate::engine::save_io::apply_msav_building_tail_revision;
    let mut pad = DynamicTile {
        block: 429,
        production_progress: 0.375,
        ..Default::default()
    };
    for tail in [
        vec![],
        vec![0; 3],
        vec![0; 5],
        f32::NAN.to_be_bytes().to_vec(),
        1.5f32.to_be_bytes().to_vec(),
        (-0.01f32).to_be_bytes().to_vec(),
    ] {
        assert!(apply_msav_building_tail_revision(&mut pad, &tail, 1).is_err());
        assert_eq!(pad.production_progress, 0.375);
    }
    apply_msav_building_tail_revision(&mut pad, &[], 0).unwrap();
    assert_eq!(pad.production_progress, 0.);
}
