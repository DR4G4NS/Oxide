//! Measure a node's laser against each powered footprint, then execute
//! TypeIO toggles and replacements on a live group of buildings.
use super::*;
use crate::game::content::{block_stats, BLOCK_COUNT};
use crate::network::wire::tile_config::{apply_authorized_config, interaction};

const SOURCE: i32 = (64 << 16) | 64;
const NODES: [i16; 5] = [302, 303, 304, 319, 410];

fn pos(dx: i32, dy: i32) -> i32 {
    ((64 + dx) << 16) | (64 + dy)
}

fn reach(w: &DynamicWorld, bytes: &mut Vec<u8>, node: i16) -> usize {
    let from = erekir_tile(SOURCE, node, 0);
    let r = power::node_spec(node).unwrap().0 as i32;
    let mut offsets = vec![(6, 0), (6, 3), (8, 9)];
    for d in (r - 1)..=(r + 5) {
        offsets.push((d, 0));
        offsets.push((d, 1));
        if r < 500 {
            offsets.push((0, -d));
            offsets.push((-d, 1));
            offsets.push((d * 3 / 5, d * 4 / 5));
        }
    }
    bytes.write_s(node).unwrap();
    bytes.write_s(offsets.len() as i16).unwrap();
    let mut cases = 0;
    for (dx, dy) in offsets {
        let to = pos(dx, dy);
        bytes.write_i(to).unwrap();
        for block in 0..BLOCK_COUNT as i16 {
            if !block_stats(block).has_power {
                continue;
            }
            w.tiles.insert(to, erekir_tile(to, block, 0));
            bytes
                .write_bool(power::link_valid_for_node(w, &from, to))
                .unwrap();
            cases += 1;
        }
        w.tiles.remove(&to);
    }
    cases
}

fn points(links: &[i32]) -> Vec<u8> {
    let mut bytes = vec![8, links.len() as u8];
    for &target in links {
        bytes.write_s(((target >> 16) - 64) as i16).unwrap();
        bytes.write_s((target - 64) as i16).unwrap();
    }
    bytes
}

fn toggle(target: i32) -> Vec<u8> {
    let mut bytes = vec![1];
    bytes.write_i(target).unwrap();
    bytes
}

fn changes(w: &DynamicWorld, bytes: &mut Vec<u8>, node: i16) {
    let cap = power::node_spec(node).unwrap().1;
    let other = if node == 319 { 319 } else { 306 };
    let targets = if node == 319 {
        vec![pos(5, 0), pos(0, 5), pos(-5, 0)]
    } else {
        (-6i32..=6)
            .flat_map(|x| (-6i32..=6).map(move |y| (x, y)))
            .filter(|(x, y)| {
                x.abs().max(y.abs()) > 1
                    && (2 * x.abs() - 1).max(0).pow(2) + (2 * y.abs() - 1).max(0).pow(2) < 144
            })
            .map(|(x, y)| pos(x, y))
            .take(cap + 2)
            .collect()
    };
    assert_eq!(targets.len(), cap + 2);
    bytes.write_s(node).unwrap();
    bytes.write_s(other).unwrap();
    bytes.write_b(targets.len() as u8).unwrap();
    w.tiles.clear();
    for (p, block) in std::iter::once((SOURCE, node)).chain(targets.iter().map(|&p| (p, other))) {
        bytes.write_i(p).unwrap();
        let mut tile = erekir_tile(p, block, 0);
        tile.occupied = block_footprint(w, p, block).unwrap();
        w.tiles.insert(p, tile);
    }
    rebuild_footprints(w);
    let (a, b) = (targets[0], targets[1]);
    let mut single = vec![7];
    single.write_i((b >> 16) - 64).unwrap();
    single.write_i((b as i16 - 64) as i32).unwrap();
    let actions = [
        toggle(a),
        single,
        toggle(a),
        points(&[]),
        points(&targets[..cap]),
        points(&targets[1..=cap]),
        toggle(a),
        points(&[a, a, b]),
        points(&[a, a, b]),
        points(&[]),
        points(&[b; 255]),
        points(&[]),
        toggle(a),
        toggle(a + 1),
        toggle(a),
        points(&[]),
    ];
    bytes.write_b(actions.len() as u8).unwrap();
    for config in actions {
        bytes.write_s(config.len() as i16).unwrap();
        bytes.extend_from_slice(&config);
        let tile = w.tiles.get(&SOURCE).unwrap().clone();
        apply_authorized_config(w, &tile, &config);
        let tile = w.tiles.get(&SOURCE).unwrap().clone();
        let value = interaction::value(&tile).unwrap();
        bytes.write_s(value.len() as i16).unwrap();
        bytes.extend_from_slice(&value);
        let links = crate::network::buildings::snapshot::power_node_links(
            &tile,
            w.width,
            w.height,
            Some(w),
        );
        bytes.write_b(links.len() as u8).unwrap();
        for p in links {
            bytes.write_i(p).unwrap()
        }
        assert!(tile.power_links.len() <= cap);
        for p in &targets {
            let reverse = w.tiles.get(p).unwrap().power_links.clone();
            assert!(reverse.is_empty() || reverse == [SOURCE]);
            assert_eq!(!reverse.is_empty(), tile.power_links.contains(p));
            bytes.write_bool(!reverse.is_empty()).unwrap();
        }
    }
    w.tiles.clear();
    w.tile_footprint.clear();
}

#[test]
fn power_node_reach_and_reconfiguration_follow_live_link_capacity() {
    let mut w = erekir_test_world();
    w.width = 600;
    w.height = 128;
    let cells = (w.width * w.height) as usize;
    w.base_blocks.resize(cells, 0);
    w.base_centers.resize(cells, false);
    w.floors.resize(cells, 0);
    w.overlays.resize(cells, 0);
    let mut bytes = Vec::new();
    let mut samples = 0;
    for node in NODES {
        samples += reach(&w, &mut bytes, node);
        changes(&w, &mut bytes, node);
    }
    assert_eq!(samples, (38 * 4 + 17) * 129);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("node-links.bin"), bytes).unwrap();
    }
}
