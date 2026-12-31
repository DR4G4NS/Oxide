//! Compare an observer before and after every factory plan and upgrade.
//! The last sample after completion also checks the extra consumption
//! opportunity when the output is already held by a reconstructor.
mod handoff;
mod offer;

use super::*;
use crate::network::{
    buildings::{activity, block_footprint, placement::after_placement},
    economy::{
        inventory_total, liquids::set_crafter_liquid, reconstructor_recipe, reconstructor_upgrade,
        stored_liquid_amount, unit_factory_recipe,
    },
    outbound::NOOP,
    units::passenger_body,
    wire::tile_config::factory_plan_config,
    world::CarriedPayload,
};
use std::collections::HashMap;

const OBSERVER: i32 = (24 << 16) | 24;
const PROGRAM: &str = "getblock building maker 14 14
sensor fraction maker @progress
sensor used maker @efficiency
sensor held maker @payloadCount
sensor stock maker @silicon
sensor total maker @totalItems
sensor fluid maker @totalLiquids
end";

#[test]
fn unit_blocks_report_work_and_consume_inputs_in_processor_order() {
    let mut cases = Vec::new();
    for block in (377..=383).chain(386..=392) {
        if reconstructor_recipe(block).is_some() {
            for kind in 0..70 {
                if reconstructor_upgrade(block, kind).is_some() {
                    cases.push((block, -1, kind));
                }
            }
        } else {
            for plan in 0..if block >= 386 { 1 } else { 3 } {
                if unit_factory_recipe(block, &factory_plan_config(plan)).is_some() {
                    cases.push((block, plan, -1));
                }
            }
        }
    }

    let mut trace = Vec::new();
    trace.write_utf(PROGRAM).unwrap();
    trace.write_i((cases.len() * 4) as i32).unwrap();
    let mut counts = [0; 4];
    for (block, plan, input) in cases {
        for first in [true, false] {
            for near in [true, false] {
                let world = logic_test_world("unit production");
                let choice = if plan < 0 {
                    vec![0]
                } else {
                    factory_plan_config(plan)
                };
                let (duration, items, liquid, rate) = if input < 0 {
                    let p = unit_factory_recipe(block, &choice).unwrap();
                    (p.build_time, p.requirements, -1, 0.)
                } else {
                    let p = reconstructor_recipe(block).unwrap();
                    (p.build_time, p.items, p.liquid_id, p.liquid_rate)
                };
                let progress = if near { duration - 4.25 } else { 0. };
                let supply = rate * if near { 12. } else { 2.25 };
                trace.write_s(block).unwrap();
                trace.write_s(plan).unwrap();
                trace.write_s(input).unwrap();
                trace.write_bool(first).unwrap();
                trace.write_f(progress).unwrap();
                trace.write_s(liquid).unwrap();
                trace.write_f(supply).unwrap();
                trace.write_i(items.len() as i32).unwrap();
                for &(id, amount) in items {
                    trace.write_s(id).unwrap();
                    trace.write_i(2 * amount).unwrap();
                }
                let positions = if first {
                    [OBSERVER, CELL]
                } else {
                    [CELL, OBSERVER]
                };
                for (sequence, position) in positions.into_iter().enumerate() {
                    let (block, config) = if position == CELL {
                        (block, choice.clone())
                    } else {
                        (443, config(PROGRAM, &[]))
                    };
                    let occupied = block_footprint(&world, position, block).unwrap();
                    for &cell in &occupied {
                        assert!(world.tile_footprint.insert(cell, position).is_none());
                    }
                    world.tiles.insert(
                        position,
                        DynamicTile {
                            position,
                            block,
                            occupied,
                            config: config.clone(),
                            team: 1,
                            generation: sequence as u64 + 1,
                            ..Default::default()
                        },
                    );
                    after_placement(&world, position, &config);
                }
                let payload = (input >= 0).then(|| {
                    let mut u = passenger_body(&world, input, 1, 37, 0.).unwrap();
                    u.x = 112.;
                    u.y = 112.;
                    Box::new(CarriedPayload::Unit(u))
                });
                {
                    let mut t = world.tiles.get_mut(&CELL).unwrap();
                    t.inventory = items.iter().map(|&(id, amount)| (id, 2 * amount)).collect();
                    t.payload = payload;
                    t.production_progress = progress;
                    if liquid >= 0 {
                        set_crafter_liquid(&mut t, liquid, supply);
                    }
                }
                for tick in 0..16 {
                    let dt = [1., 0.5, 1.25, 1.5, 1.][tick % 5];
                    let energy = [1., 0.25, 0.875, 0., 1.][tick % 5];
                    let enabled = !matches!(tick, 2 | 6 | 13);
                    trace.write_f(dt).unwrap();
                    trace.write_f(energy).unwrap();
                    trace.write_bool(enabled).unwrap();
                    {
                        let mut t = world.tiles.get_mut(&CELL).unwrap();
                        t.enabled = enabled;
                        t.power_stored = energy;
                    }
                    *world.game_state.simulation_time.write() += dt;
                    let power = HashMap::from([(CELL, energy)]);
                    activity::simulate_active_buildings(&world, &NOOP, dt, &power);
                    {
                        let state = world.logic_executors.get(&OBSERVER).unwrap();
                        for name in ["fraction", "used", "held", "stock", "total", "fluid"] {
                            trace.write_f(var_num(&state, name) as f32).unwrap();
                        }
                        counts[0] += i32::from(var_num(&state, "used") > 0.);
                    }
                    let t = world.tiles.get(&CELL).unwrap();
                    trace.write_f(t.production_progress).unwrap();
                    let left = stored_liquid_amount(&t, liquid);
                    trace.write_f(left).unwrap();
                    trace.write_i(inventory_total(&t.inventory)).unwrap();
                    let kind = match t.payload.as_deref() {
                        Some(CarriedPayload::Unit(u)) => u.unit_type,
                        _ => -1,
                    };
                    trace.write_s(kind).unwrap();
                    trace.write_bool(t.modifiers.power_ready.unwrap()).unwrap();
                    let machine = t.clone();
                    drop(t);
                    trace
                        .write_bool(crate::network::economy::unit_power_request(
                            &world, &machine,
                        ))
                        .unwrap();
                    counts[1] += i32::from(kind != input);
                    counts[2] += i32::from(left > 0.);
                    counts[3] += 1;
                    let keep = matches!(tick, 1 | 6 | 9 | 10 | 14);
                    trace.write_bool(keep).unwrap();
                    if keep {
                        let saved = machine;
                        checkpoint(&mut trace, &saved, liquid, dt, energy);
                        let bytes = serde_json::to_vec(&saved).unwrap();
                        let restart: DynamicTile = serde_json::from_slice(&bytes).unwrap();
                        assert_eq!(saved.modifiers.constructing, restart.modifiers.constructing);
                        assert_eq!(
                            saved.modifiers.base_efficiency,
                            restart.modifiers.base_efficiency
                        );
                        world.tiles.insert(CELL, restart);
                    }
                }
            }
        }
    }
    assert_eq!(counts, [1246, 548, 920, 2816]);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join("unit-production.bin"),
            trace,
        )
        .unwrap();
    }
}

// A native save holds the previous efficiency bytes but never the transient
// upgrade decision. Run one update from that save beside the JSON timeline.
fn checkpoint(trace: &mut Vec<u8>, t: &DynamicTile, liquid: i16, dt: f32, energy: f32) {
    use crate::{
        engine::save_io::{read_carried_payload, write_msav_building_chunk_for_version},
        network::economy::unit_production_turn,
    };
    let chunk = write_msav_building_chunk_for_version(t, 13).unwrap();
    let mut payload = vec![1, 1];
    payload.write_s(t.block).unwrap();
    payload.extend_from_slice(&chunk[4..]);
    let mut input = std::io::Cursor::new(payload.as_slice());
    let Some(CarriedPayload::Build(b)) = read_carried_payload(&mut input).unwrap() else {
        panic!("missing unit block {}", t.block)
    };
    assert_eq!(input.position() as usize, payload.len());
    trace.extend_from_slice(&chunk);
    let mut live = b.tile.into_world_tile();
    live.position = CELL;
    live.occupied.clone_from(&t.occupied);
    assert!(!live.modifiers.constructing);
    trace
        .write_f(live.modifiers.base_efficiency.unwrap())
        .unwrap();
    let world = logic_test_world("unit block restore");
    world.tiles.insert(CELL, live.clone());
    unit_production_turn(&world, &NOOP, live, dt, energy);
    let updated = world.tiles.get(&CELL).unwrap();
    trace
        .write_f(updated.modifiers.base_efficiency.unwrap())
        .unwrap();
    trace.write_f(updated.production_progress).unwrap();
    trace
        .write_f(stored_liquid_amount(&updated, liquid))
        .unwrap();
    trace.write_i(inventory_total(&updated.inventory)).unwrap();
}
