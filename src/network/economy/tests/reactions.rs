use super::{ducts::record, erekir_test_world, erekir_tile};
use crate::{
    game::content::{block_health, block_stats},
    network::{
        buildings::{base::set_liquid, placement::after_placement},
        codec::Writes,
        economy::update_liquid_network,
        outbound::NOOP,
        world::{stamp_new_building, DynamicTile, DynamicWorld},
    },
};
use std::collections::HashMap;

const START: i32 = (12 << 16) | 14;
const EAST: i32 = 1 << 16;

fn place(w: &DynamicWorld, pos: i32, id: i16, team: u8) {
    let mut t = erekir_tile(pos, id, 0);
    t.health = block_health(id);
    t.team = team;
    t.occupied = vec![pos];
    t.enabled = pos == START || id == 297;
    stamp_new_building(w, &mut t);
    w.tiles.insert(pos, t);
    after_placement(w, pos, &[]);
}

fn fill(t: &mut DynamicTile, liquid: i16, amount: f32) {
    t.health = block_health(t.block);
    t.liquid_inventory.clear();
    t.stored_liquid = -1;
    set_liquid(t, liquid, amount);
}

fn trace(data: &mut Vec<u8>, block: i16, layout: u8) {
    let w = erekir_test_world();
    let pressure = block_stats(block).liquid_pressure;
    let cap = block_stats(block).liquid_capacity;
    let sink = START + if layout == 4 { 2 } else { 1 } * EAST;
    let continuous = layout == 8;
    place(&w, START, block, 1);
    if layout == 4 {
        place(&w, START + EAST, 297, 1);
    }
    place(&w, sink, 289, if layout == 5 { 2 } else { 1 });
    let multiplier = if continuous {
        32.
    } else if layout == 7 {
        2.
    } else {
        1.
    };
    w.wave_rules.write().block_health_multiplier = multiplier;
    w.game_state.extras.destruction.lock().rand.set_seed(1876);
    data.write_s(block).unwrap();
    data.push(layout);
    data.write_f(multiplier).unwrap();
    let count = if continuous { 480 } else { 121 };
    data.write_s(count).unwrap();
    for step in 0..count {
        let dt = [1., 0.75, 1.25, 2.5][step as usize % 4];
        let (send, receive) = if continuous {
            (1, 2)
        } else {
            (step / 11, step % 11)
        };
        let initial = if layout == 1 {
            cap / 10. / pressure
        } else {
            cap * 0.75
        };
        let other = if layout == 2 {
            12.
        } else if layout == 3 {
            12.001
        } else {
            60.
        };
        data.write_f(dt).unwrap();
        if !continuous || step == 0 {
            data.write_s(send).unwrap();
            data.write_s(receive).unwrap();
            data.write_f(initial).unwrap();
            data.write_f(other).unwrap();
            let mut source = w.tiles.get_mut(&START).unwrap();
            source.enabled = layout != 6;
            fill(&mut source, send, initial);
            drop(source);
            fill(&mut w.tiles.get_mut(&sink).unwrap(), receive, other);
        }
        *w.game_state.simulation_time.write() = f32::from(step + 1) * 4.;
        update_liquid_network(&w, &NOOP, dt, &HashMap::new());
        let pending: HashMap<_, _> = crate::network::buildings::health::take_updates(&w)
            .into_iter()
            .collect();
        for p in [START, sink] {
            let t = w.tiles.get(&p).unwrap().clone();
            data.write_f(t.health).unwrap();
            data.write_f(t.liquid_amount).unwrap();
            if let Some(&sample) = pending.get(&p) {
                assert_eq!(sample, t.health);
            }
            if continuous && (step + 1) % 120 == 0 {
                record(data, &w, p, i32::from(step + 1));
            }
        }
        if continuous {
            assert_eq!(pending.len(), 2);
            assert_eq!(w.tiles.get(&START).unwrap().liquid_amount, initial);
        } else if block == 289 || matches!(layout, 2 | 4 | 5) {
            assert!(pending.is_empty());
        }
        data.write_l(
            w.game_state
                .extras
                .destruction
                .lock()
                .rand
                .clone()
                .next_long(),
        )
        .unwrap();
    }
}

#[test]
fn pressure_reactions_compare_all_pairs_and_coalesced_damage() {
    let mut data = Vec::new();
    for block in [286, 287, 288, 296, 298, 289] {
        for layout in 0..8 {
            trace(&mut data, block, layout);
        }
    }
    trace(&mut data, 286, 8);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join("liquid-reactions.bin"),
            data,
        )
        .unwrap();
    }
}

#[test]
fn lethal_contact_retires_both_buildings_and_pending_health() {
    let w = erekir_test_world();
    let end = START + EAST;
    w.strategy.health.mark_building(START);
    w.strategy.health.mark_building(end);
    for (pos, block, liquid) in [(START, 286, 1), (end, 289, 2)] {
        place(&w, pos, block, 1);
        let mut t = w.tiles.get_mut(&pos).unwrap();
        t.health = 1.;
        set_liquid(&mut t, liquid, 18.);
    }
    *w.game_state.simulation_time.write() = 1.;
    assert!(update_liquid_network(&w, &NOOP, 1., &HashMap::new()));
    assert!(crate::network::buildings::health::take_updates(&w).is_empty());
    assert!(!w.strategy.health.has_changes());
    for p in [START, end] {
        assert!(w.tiles.get(&p).is_none_or(|t| t.block == 0));
    }
}
