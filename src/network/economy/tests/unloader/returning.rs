//! A full source can share an edge with both the unloader and the
//! downstream gate. Choosing after removal creates a spurious return path.
use super::*;
use crate::network::economy::offset_position;

const SILICON: i16 = 9;

#[test]
fn unloaders_resolve_the_gate_before_opening_a_slot_in_the_source() {
    let mut bytes = Vec::new();
    let mut arrivals = [0; 2];
    for layout in 0..32 {
        run(&mut bytes, layout, &mut arrivals);
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(
            std::path::PathBuf::from(dir).join("unloader-loop.bin"),
            bytes,
        )
        .unwrap();
    }
    assert_eq!(arrivals, [768, 944]);
}

fn run(data: &mut Vec<u8>, layout: u8, arrivals: &mut [i32; 2]) {
    let w = erekir_test_world();
    let forward = layout % 4;
    let flank = (forward + if layout & 4 == 0 { 1 } else { 3 }) % 4;
    let chain = layout & 8 != 0;
    let kind = if layout & 16 == 0 { 269 } else { 268 };
    let first = offset_position(A, forward);
    let gate = if chain {
        offset_position(first, forward)
    } else {
        first
    };
    let straight = offset_position(gate, forward);
    let other = offset_position(gate, (flank + 2) % 4);
    let near = offset_position(A, flank);
    let far = offset_position(offset_position(first, flank), flank);
    let storage = if chain {
        far
    } else {
        // Even-sized buildings use the south-west cell of the footprint.
        ((near >> 16).min(far >> 16) << 16) | (near & 0xffff).min(far & 0xffff)
    };
    let block = if chain { 346 } else { 345 };
    let capacity = crate::game::content::block_stats(block).item_capacity;
    for (pos, id) in [
        (A, 270),
        (storage, block),
        (gate, kind),
        (straight, 266),
        (other, 266),
    ] {
        put(&w, pos, id, pos as u64);
        let cells = w.tiles.get(&pos).unwrap().occupied.clone();
        for cell in cells {
            assert!(
                w.tile_footprint.insert(cell, pos).is_none(),
                "layout={layout} cell={cell} pos={pos}"
            );
        }
    }
    if chain {
        put(&w, first, 264, first as u64);
        w.tiles.get_mut(&first).unwrap().config = sorter_config(SILICON);
    }
    w.tiles.get_mut(&gate).unwrap().enabled = kind == 269;
    w.tiles.get_mut(&A).unwrap().config = sorter_config(SILICON);
    for p in [storage, first, gate, straight, other] {
        data.write_i(p).unwrap();
    }
    data.write_s(block).unwrap();
    data.write_s(kind).unwrap();
    data.write_i(capacity).unwrap();
    for tick in 1..=480 {
        let full = tick % 36 < 18;
        let available = capacity - i32::from(!full);
        let open = tick % 60 >= 30;
        w.tiles.get_mut(&storage).unwrap().inventory = vec![(SILICON, available)];
        for p in [straight, other] {
            let mut receiver = w.tiles.get_mut(&p).unwrap();
            let blocked = p == other && !open;
            receiver.stored_amount = i32::from(blocked);
            receiver.stored_item = if blocked { 20 } else { -1 };
        }
        data.write_i(available).unwrap();
        data.write_bool(open).unwrap();
        simulate_unloaders(&w, 1.);
        let after = inventory_count(&w.tiles.get(&storage).unwrap().inventory, SILICON);
        data.write_i(after).unwrap();
        let mut sent = 0;
        for (i, p) in [straight, other].into_iter().enumerate() {
            let receiver = w.tiles.get(&p).unwrap();
            data.write_s(receiver.stored_item).unwrap();
            if receiver.stored_item == SILICON {
                sent += 1;
                arrivals[i] += 1;
            }
        }
        assert_eq!(available - after, sent, "layout={layout} tick={tick}");
        data.write_b(w.tiles.get(&gate).unwrap().rotation).unwrap();
        data.write_f(w.tiles.get(&A).unwrap().transport_progress)
            .unwrap();
        record(data, &w, A, tick);
    }
}
