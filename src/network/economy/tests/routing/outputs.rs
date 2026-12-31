//! GenericCrafter.offload and dump share a cursor, including attempts
//! against ports that are temporarily full.
use super::*;
use crate::{
    engine::msav_roundtrip::{load_msav_world, save_msav_world},
    network::{
        buildings::{
            construction::block_footprint,
            placement::{after_placement, remove_building_from_world},
        },
        codec::Reads,
        economy::{crafting, inventory_count},
        wire::persistence::tile_tests::restarted,
        world::{stamp_new_building, DynamicWorld},
    },
};
use std::{collections::HashMap, io::Read, path::PathBuf, sync::Arc};

fn ports() -> [i32; 8] {
    [
        (2, 0),
        (2, 1),
        (1, 2),
        (0, 2),
        (-1, 1),
        (-1, 0),
        (0, -1),
        (1, -1),
    ]
    .map(|(x, y)| CENTER + (x << 16) + y)
}

pub(super) fn place(w: &DynamicWorld, pos: i32, block: i16, id: Option<u64>) {
    let mut tile = erekir_tile(pos, block, 0);
    tile.occupied = block_footprint(w, pos, block).unwrap();
    tile.health = crate::game::content::block_health(block);
    if let Some(identity) = id {
        tile.generation = identity;
    } else {
        stamp_new_building(w, &mut tile);
    }
    w.tiles.insert(pos, tile);
    after_placement(w, pos, &[]);
}

fn order(w: &DynamicWorld) -> Vec<u8> {
    let t = w.tiles.get(&CENTER).unwrap().clone();
    router::neighbors(w, &t)
        .into_iter()
        .map(|(p, _)| ports().iter().position(|&q| q == p).unwrap() as u8)
        .collect()
}

fn compare_order(w: &DynamicWorld, input: &mut Option<&[u8]>) -> usize {
    let actual = order(w);
    assert_eq!(actual.len(), 8);
    input.as_mut().map_or(0, |r| {
        let mut expected = [0; 8];
        r.read_exact(&mut expected).unwrap();
        usize::from(actual != expected)
    })
}

fn turn(w: &DynamicWorld, tick: usize) -> (u8, u8) {
    for (i, p) in ports().iter().enumerate() {
        let mut q = w.tiles.get_mut(p).unwrap();
        let full = tick % 80 < 10 || (tick + 13 * i) % 53 <= 9;
        q.stored_item = if full { 3 } else { -1 };
        q.stored_amount = i32::from(full);
    }
    let mut center = w.tiles.get(&CENTER).unwrap().clone();
    let count = if tick % 64 == 1 {
        7
    } else {
        inventory_count(&center.inventory, 9)
    };
    center.inventory = vec![(4, 10), (5, 10)];
    if count > 0 {
        center.inventory.push((9, count));
    }
    crafting::advance(w, center, 1., 1., 0.);
    let mut mask = 0u8;
    for (i, p) in ports().iter().enumerate() {
        let q = w.tiles.get(p).unwrap();
        if q.stored_item == 9 {
            assert_eq!(q.stored_amount, 1);
            mask |= 1 << i;
        }
    }
    let stock = inventory_count(&w.tiles.get(&CENTER).unwrap().inventory, 9);
    (mask, stock as u8)
}

#[test]
fn smelter_output_order_survives_native_and_json_restarts_and_port_replacement() {
    let input = std::env::var_os("OXIDE_PORT_READBACK")
        .map(|dir| std::fs::read(PathBuf::from(dir).join("craft-ports.bin")).unwrap());
    let mut oracle = input.as_deref();
    let mut base = erekir_test_world();
    base.floors.fill(33);
    let native = save_msav_world(&base).unwrap();
    let mut mismatches = [0; 3];
    let mut delivered = 0;
    let mut snapshots = 0;
    for variant in 0..6 {
        let before = variant % 3 * 4;
        let next = |i| if variant < 3 { (i + 1) % 8 } else { 7 - i };
        let mut w = load_msav_world(&native, "workshop").unwrap();
        let mut source = native.clone();
        for phase in 0..2 {
            let hashes = oracle
                .as_mut()
                .map(|r| std::array::from_fn::<_, 8, _>(|_| r.read_i().unwrap() as u32 as u64));
            if phase == 0 {
                for i in 0..=8 {
                    if i == before {
                        place(&w, CENTER, 183, None);
                    }
                    if i != 8 {
                        let j = next(i);
                        place(&w, ports()[j], 266, hashes.map(|h| h[j]));
                    }
                }
                if hashes.is_none() {
                    let appended = (before..8).map(|i| next(i) as u8).collect::<Vec<_>>();
                    assert_eq!(&order(&w)[before..], appended);
                }
            } else {
                source = save_msav_world(&w).unwrap();
                w = load_msav_world(&source, "reloaded smelter").unwrap();
                if let Some(ids) = hashes {
                    for (p, id) in ports().iter().zip(ids) {
                        w.tiles.get_mut(p).unwrap().generation = id;
                    }
                    // Rebuild through the same selector as a native host.
                    // Only the port identities have been substituted.
                    w.strategy.heat.lock().remove(CENTER);
                    crate::network::buildings::construction::initialize_proximity(&w);
                }
            }
            if oracle.is_none() && (phase == 1 || before == 8) {
                let t = w.tiles.get(&CENTER).unwrap().clone();
                let expected = router::proximity::ordered_peers(&w, &t, None);
                let actual = order(&w)
                    .into_iter()
                    .map(|i| ports()[usize::from(i)])
                    .collect::<Vec<_>>();
                assert_eq!(actual, expected);
            }
            mismatches[0] += compare_order(&w, &mut oracle);
            for tick in 1..=480 {
                if tick == 160 {
                    let pos = ports()[next(0)];
                    remove_building_from_world(&w, pos).unwrap();
                    let id = oracle.as_mut().map(|r| r.read_i().unwrap() as u32 as u64);
                    place(&w, pos, 266, id);
                    mismatches[0] += compare_order(&w, &mut oracle);
                    if oracle.is_none() {
                        assert_eq!(order(&w).last(), Some(&(next(0) as u8)));
                    }
                }
                let (mask, stock) = turn(&w, tick);
                delivered += mask.count_ones();
                if let Some(r) = oracle.as_mut() {
                    mismatches[1] += usize::from(mask != r.read_b().unwrap());
                    mismatches[2] += usize::from(stock != r.read_b().unwrap());
                }
                if tick % 120 == 0 {
                    let t = w.tiles.get(&CENTER).unwrap().clone();
                    let power = HashMap::from([(CENTER, 1.)]);
                    let packet = encode_block_snapshot(&w, &t, &power).unwrap().unwrap();
                    let decoded = read_tcp_packet(packet.as_slice()).unwrap();
                    if let Some(r) = oracle.as_mut() {
                        let mut bytes = vec![0; r.read_i().unwrap() as usize];
                        r.read_exact(&mut bytes).unwrap();
                        assert_eq!(&decoded[11..], bytes, "{variant}/{phase} tick {tick}");
                    }
                    snapshots += 1;
                }
                if matches!(tick, 119 | 321) {
                    let prior = order(&w);
                    w = Arc::new(restarted(&w, "partial inventory", &source));
                    assert_eq!(order(&w), prior);
                }
            }
        }
    }
    assert!(oracle.is_none_or(|r| r.is_empty()));
    assert_eq!((delivered, snapshots), (798, 48));
    assert_eq!(mismatches, [0; 3], "order, recipients, retained stock");
}

#[test]
fn smelter_output_contacts_allow_legacy_saves_but_reject_stale_or_duplicate_ports() {
    use crate::network::wire::persistence::{load_tiles, tile_tests::checkpoint};
    use serde_json::{json, Value};
    use std::fs;
    let mut base = erekir_test_world();
    base.floors.fill(33);
    let native = save_msav_world(&base).unwrap();
    let w = load_msav_world(&native, "smelter exits").unwrap();
    place(&w, CENTER, 183, None);
    for p in ports() {
        place(&w, p, 266, None);
    }
    let path = checkpoint(&w);
    let raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let read = |data: &Value| {
        fs::write(&path, serde_json::to_vec(data).unwrap()).unwrap();
        load_tiles(&path, Some((w.width, w.height)))
    };
    let heat = &raw["terrain"]["heat"];
    assert_eq!(heat["sites"], json!([]));
    assert_eq!(heat["outputs"][0]["peers"], json!(ports()));
    assert!(read(&raw).is_ok());
    let mut legacy = raw.clone();
    legacy["terrain"]["heat"]
        .as_object_mut()
        .unwrap()
        .remove("outputs");
    assert!(read(&legacy).is_ok());
    for (field, value) in [
        ("age", json!(u64::MAX)),
        ("pos", json!(ports()[0])),
        ("peers", json!([ports()[1], ports()[1]])),
        ("peers", json!([CENTER])),
        ("peers", json!([-1])),
        ("root", json!(0)),
    ] {
        let mut bad = raw.clone();
        bad["terrain"]["heat"]["outputs"][0][field] = value;
        assert!(read(&bad).is_err(), "accepted invalid {field}");
    }
    fs::remove_file(path).unwrap();
}
