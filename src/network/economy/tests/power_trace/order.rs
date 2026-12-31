//! Compare native network merges, then read the same battery bank through
//! ordinary updates, including non-associative additions around a large cell.
use super::{
    erekir_test_world, place, read_battery, snapshot, update_power_network, DynamicWorld, Writes,
};
use crate::network::economy::{grid_order, power_role_vertices};

fn connect(w: &DynamicWorld, from: i32, to: i32) {
    w.tiles.get_mut(&from).unwrap().power_links.push(to);
    w.tiles.get_mut(&to).unwrap().power_links.push(from);
}

fn layout(case: usize) -> (DynamicWorld, Vec<i32>, Vec<i32>) {
    let w = erekir_test_world();
    let pos = |x: i32, y: i32| {
        let x = if case & 1 == 0 { x } else { 38 - x };
        let y = if case & 2 == 0 { y } else { 38 - y };
        (x << 16) | y
    };
    let mut sites = vec![];
    let mut banks = vec![];
    let mut nodes = vec![];
    // An extractor can hear a conduit update before its first cell.
    // It already knows the node across the gap at that point.
    for i in 0..4 {
        let x = 5 + i * 9;
        let node = pos(x, 19);
        let pump = pos(x, 13);
        let inlet = pos(x, if case & 2 == 0 { 12 } else { 11 });
        for (p, block) in [(node, 303), (pump, 329), (inlet, 286)] {
            place(&w, p, block, 100 - sites.len() as u64);
            sites.push(p);
        }
        w.tiles.get_mut(&pump).unwrap().enabled = false;
        nodes.push(node);
        let mut members = vec![pump];
        for (dx, y, id) in [(-3, 16, 306), (3, 21, 306), (0, 25, 307), (-3, 27, 306)] {
            let p = pos(x + dx, y);
            place(&w, p, id, 100 - sites.len() as u64);
            sites.push(p);
            banks.push(p);
            members.push(p);
        }
        members.rotate_left(case / 4);
        for p in members {
            connect(&w, node, p);
        }
    }
    for pair in nodes.windows(2) {
        connect(&w, pair[0], pair[1]);
    }
    grid_order::initialize(&w);
    (w, sites, banks)
}

fn order(w: &DynamicWorld) -> Vec<i32> {
    power_role_vertices(w)
        .iter()
        .map(|(t, _)| t.position)
        .collect()
}

fn write_layout(w: &DynamicWorld, sites: &[i32], banks: &[i32], bytes: &mut Vec<u8>) {
    bytes.write_i(sites.len() as i32).unwrap();
    for p in sites {
        let t = w.tiles.get(p).unwrap();
        bytes.write_i(*p).unwrap();
        bytes.write_s(t.block).unwrap();
        bytes.write_bool(t.enabled).unwrap();
        bytes.write_i(t.power_links.len() as i32).unwrap();
        for q in &t.power_links {
            bytes.write_i(*q).unwrap();
        }
    }
    let members = order(w);
    assert_eq!(members.len(), 24);
    for pos in members {
        bytes.write_i(pos).unwrap();
    }
    for p in banks {
        bytes.write_i(*p).unwrap();
    }
}

#[test]
fn native_grid_merges_keep_battery_sums_in_member_order() {
    let mut bytes = Vec::new();
    for case in 0..12 {
        let (w, sites, banks) = layout(case);
        write_layout(&w, &sites, &banks, &mut bytes);
        let members = order(&w);
        let key = banks[0];
        let generation = w.tiles.get(&key).unwrap().generation;
        for tick in 1..=480usize {
            for (i, p) in banks.iter().enumerate() {
                let level = ((tick * 127 + i * 371 + case * 43) % 1021) as f32 / 1021.;
                let enabled = (i * 37 + tick) % 11 != 0;
                let mut t = w.tiles.get_mut(p).unwrap();
                t.enabled = enabled;
                read_battery(&mut t, level);
                bytes.write_f(level).unwrap();
                bytes.write_bool(enabled).unwrap();
            }
            let power = update_power_network(&w, 1.);
            let reading = w.game_state.extras.power_meter.read().values[&(key, generation)];
            bytes.write_f(reading.stored).unwrap();
            bytes.write_f(reading.capacity).unwrap();
            if tick % 120 == 0 {
                snapshot(&w, key, &power, &mut bytes);
                let tiles = w
                    .tiles
                    .iter()
                    .map(|t| t.value().clone())
                    .collect::<Vec<_>>();
                let saved = grid_order::capture(&w, &tiles);
                assert!(grid_order::valid(&saved, &w.tiles));
                assert_eq!(saved, members);
                grid_order::resume(&w, &[]);
                assert_ne!(order(&w), members);
                grid_order::resume(&w, &saved);
                assert_eq!(order(&w), members);
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_GRID_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("grid-order.bin"), bytes).unwrap();
    }
}

#[test]
fn saved_grid_order_rejects_unknown_members_and_separates_replacements() {
    let (w, sites, banks) = layout(1);
    let positions = order(&w);
    let key = banks[4];
    assert!(!grid_order::valid(&[key, key], &w.tiles));
    assert!(!grid_order::valid(&[i32::MAX], &w.tiles));
    assert!(!grid_order::valid(&[sites[2]], &w.tiles));
    let mut state = crate::network::world::TerrainEdits::capture(&w.game_state);
    let value = serde_json::to_value(&state).unwrap();
    assert!(value.get("power_order").is_none());
    let legacy = serde_json::from_value::<crate::network::world::TerrainEdits>(value).unwrap();
    assert!(legacy.power_order.is_empty());
    let old = w.tiles.get(&key).unwrap().generation;
    w.tiles.get_mut(&key).unwrap().generation = old + 1000;
    let tiles = w.tiles.iter().map(|t| t.clone()).collect::<Vec<_>>();
    state.power_order = grid_order::capture(&w, &tiles);
    // A map with no terrain edits can still have connected buildings.
    let mut file: crate::network::world::PersistedWorld =
        serde_json::from_value(serde_json::json!({"version":15, "tiles":[], "core_items":[]}))
            .unwrap();
    file.terrain.power_order = state.power_order;
    let saved = serde_json::to_vec(&file).unwrap();
    let restored = serde_json::from_slice::<crate::network::world::PersistedWorld>(&saved)
        .unwrap()
        .terrain;
    let kept = positions
        .into_iter()
        .filter(|&p| p != key)
        .collect::<Vec<_>>();
    assert_eq!(restored.power_order, kept);
    grid_order::resume(&w, &restored.power_order);
    let mut expected = kept;
    expected.push(key);
    assert_eq!(order(&w), expected);
}
