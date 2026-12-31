//! Drive complete paths to a live core. Sector production, objective counts
//! and actual stored amounts need not agree when a core burns overflow.
use super::super::{ducts::record, erekir_test_world, erekir_tile, sorter_config};
use crate::{
    compat_target::SimulationVersion,
    game::content::block_size,
    network::{
        buildings::{
            block_footprint, construction::cores, duct, placement::after_placement, stack,
        },
        codec::Writes,
        core_inventory::core_item_capacity,
        economy::{accept_logistics_item_from, storage_linked_to_core, update_transport},
        simulation::campaign,
        world::DynamicWorld,
    },
};

const CENTER: i32 = (16 << 16) | 16;
const EAST: i32 = 1 << 16;
const MATERIALS: [i16; 3] = [0, 1, 4];

pub(super) fn place(w: &DynamicWorld, position: i32, id: i16, generation: u64) {
    let mut t = erekir_tile(position, id, 0);
    t.occupied = block_footprint(w, position, id).unwrap();
    t.generation = generation;
    if matches!(id, 263 | 279 | 280) {
        t.power_stored = 1.;
    }
    w.tiles.insert(position, t);
    if (339..=344).contains(&id) {
        cores::register(w, 1, position, id);
    }
    after_placement(w, position, &[]);
}

fn trace(data: &mut Vec<u8>, version: SimulationVersion, id: i16, core: i16, linked: bool) -> i32 {
    let mut w = erekir_test_world();
    w.game_state.simulation_version = version;
    campaign::test_base(&w, "serpulo-170");
    let distance = match id {
        262 | 263 | 277 => 3,
        259 | 279 => 1,
        _ => 0,
    };
    let first = CENTER - distance * EAST;
    let source = first - EAST;
    let next = CENTER + (1 + i32::from(block_size(id)) / 2) * EAST;
    let base = next + (i32::from(linked) * 2 + (i32::from(block_size(core)) - 1) / 2) * EAST;
    place(&w, source, 412, 1);
    place(&w, first, id, 2);
    let mut path = vec![first];
    if first != CENTER {
        place(&w, CENTER, id, 3);
        path.push(CENTER);
    }
    if matches!(id, 262 | 263) {
        let mut config = vec![1];
        config.write_i(CENTER).unwrap();
        w.tiles.get_mut(&first).unwrap().config = config;
    }
    if id == 264 {
        w.tiles.get_mut(&first).unwrap().config = sorter_config(0);
    }
    if linked {
        place(&w, next, 345, 4);
    }
    place(&w, base, core, 5);
    if linked {
        let tile = w.tiles.get(&next).unwrap().clone();
        assert!(storage_linked_to_core(&w, &tile));
    }
    let cap = core_item_capacity(&w, 1);
    assert!(cap > 0);
    *w.game_state.core_items.write() = vec![0; 22];
    data.write_s(id).unwrap();
    data.write_s(core).unwrap();
    data.write_bool(linked).unwrap();
    data.write_i(cap).unwrap();
    let mut accepted = 0;
    for tick in 1..=480 {
        *w.game_state.simulation_time.write() = tick as f32;
        if tick == 101 || tick == 271 {
            w.game_state
                .core_items
                .write()
                .fill(if tick == 101 { cap - 1 } else { 0 });
        }
        w.wave_rules.write().core_incinerates = (181..=270).contains(&tick);
        let item = MATERIALS[(tick as usize - 1) / 40 % 3];
        let ok = accept_logistics_item_from(&w, first, item, Some(source), 0);
        accepted += i32::from(ok);
        data.write_bool(ok).unwrap();
        for &position in &path {
            let t = w.tiles.get(&position).unwrap().clone();
            match id {
                259 | 279 => stack::advance(&w, &t, 1., 1.),
                272..=277 | 280 => duct::advance(&w, &t, 1., 1.),
                264 | 265 | 268 | 269 => false,
                _ => update_transport(&w, t, 1., 1.),
            };
        }
        let stats = w.game_state.game_stats.read().core_item_count.clone();
        for material in MATERIALS {
            let count = stats
                .iter()
                .find(|&&(key, _)| key == material)
                .map_or(0, |&(_, n)| n);
            data.write_i(w.game_state.core_items.read()[material as usize])
                .unwrap();
            data.write_i(count as i32).unwrap();
            campaign::record_deltas(&w, data, material);
        }
        if tick % 120 == 0 {
            for &position in &path {
                record(data, &w, position, tick);
            }
        }
    }
    let received = w
        .game_state
        .game_stats
        .read()
        .core_item_count
        .iter()
        .map(|p| p.1 as i32)
        .sum::<i32>();
    assert!(
        (1..=accepted).contains(&received),
        "sender={id} core={core} linked={linked}"
    );
    received
}

#[test]
fn core_routes_keep_objectives_and_sector_totals_through_congestion_and_reopening() {
    // The armored conveyor uses 0.0801 and 0.08 tiles/tick respectively.
    // Replay the other routes once and compare them with both JAR profiles.
    let mut current = Vec::new();
    let mut previous = Vec::new();
    let mut totals = [0; 2];
    for id in (257..=269).chain(272..=277).chain([279, 280]) {
        for core in [339, 342] {
            for linked in [false, true] {
                let start = current.len();
                let received = trace(&mut current, SimulationVersion::Current, id, core, linked);
                totals[0] += received;
                if id == 260 {
                    totals[1] +=
                        trace(&mut previous, SimulationVersion::Previous, id, core, linked);
                } else {
                    previous.extend_from_slice(&current[start..]);
                    totals[1] += received;
                }
            }
        }
    }
    assert_eq!(totals, [15_086, 15_036]);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        for (version, bytes) in [
            (SimulationVersion::Current, current),
            (SimulationVersion::Previous, previous),
        ] {
            let name = format!("core-routes-{}.bin", version.name());
            std::fs::write(std::path::PathBuf::from(&dir).join(name), bytes).unwrap();
        }
    }
}
