//! Compare the block batches emitted for one log of live edits. Replay
//! that log in the JAR, keeping both native and JSON reopens in the trace.
use super::{read_tcp_packet, room, DynamicWorld, Writes};
use crate::{
    engine::msav_roundtrip::{load_msav_world, save_msav_world},
    network::{
        buildings::{
            construction::replacement::set_block,
            placement::{change_building_team, remove_building_from_world},
        },
        wire::{encode::encode_block_snapshots, persistence::tile_tests::restarted},
    },
};
use std::collections::HashMap;

fn cell(n: i32) -> i32 {
    ((2 + n % 12 * 3) << 16) | (2 + n / 12 * 3)
}

fn install(w: &DynamicWorld, log: &mut Vec<u8>, n: i32, block: i16, team: u8) {
    let pos = cell(n);
    log.write_b(1).unwrap();
    log.write_i(pos).unwrap();
    log.write_s(block).unwrap();
    log.write_b(team).unwrap();
    set_block(w, pos, block, team, 0).unwrap();
}

fn capture(w: &DynamicWorld, log: &mut Vec<u8>, n: i32, team: u8) {
    let pos = cell(n);
    log.write_b(2).unwrap();
    log.write_i(pos).unwrap();
    log.write_b(team).unwrap();
    assert!(change_building_team(w, pos, team));
}

fn sample(w: &DynamicWorld, log: &mut Vec<u8>) -> Vec<Vec<u8>> {
    let sent = encode_block_snapshots(w, &HashMap::new()).unwrap();
    log.write_b(3).unwrap();
    log.write_s(sent.len().try_into().unwrap()).unwrap();
    for frame in &sent {
        log.extend(frame);
    }
    sent
}

#[test]
fn block_batches_follow_team_registration_and_rebuild_native_order_on_load() {
    let source = save_msav_world(&room()).unwrap();
    let w = load_msav_world(&source, "batches").unwrap();
    assert!(w.tiles.is_empty());
    let mut log = Vec::new();
    assert!(sample(&w, &mut log).is_empty());
    for n in (0..144).rev() {
        let kind = [345, 346, 181, 347, 348, 216, 345][n as usize % 7];
        install(&w, &mut log, n, kind, [255, 2, 1, 0, 2, 1][n as usize % 6]);
    }
    let placed = sample(&w, &mut log);
    assert!(placed.len() > 2);
    // Capturing and returning an intact building gives it a new index on
    // its original team without changing its physical age.
    for n in [142, 135, 128, 121, 114] {
        let original = w.tiles.get(&cell(n)).unwrap().team;
        capture(&w, &mut log, n, 8);
        capture(&w, &mut log, n, original);
    }
    let back = sample(&w, &mut log);
    for n in (0..144).step_by(11) {
        log.write_b(0).unwrap();
        log.write_i(cell(n)).unwrap();
        remove_building_from_world(&w, cell(n)).unwrap();
    }
    sample(&w, &mut log);
    for n in (0..144).step_by(11) {
        install(&w, &mut log, n, 345, 1);
    }
    for n in (3..144).step_by(18) {
        capture(&w, &mut log, n, 2);
    }
    let edited = sample(&w, &mut log);
    let resume = restarted(&w, "batches", &source);
    let restored = sample(&resume, &mut log);
    // SaveIO scans centers in map order, even after a live team move.
    log.write_b(4).unwrap();
    let native = load_msav_world(&save_msav_world(&resume).unwrap(), "batches").unwrap();
    let fresh = sample(&native, &mut log);
    for n in 0..144 {
        log.write_b(0).unwrap();
        log.write_i(cell(n)).unwrap();
        remove_building_from_world(&native, cell(n)).unwrap();
    }
    // 35 containers (19 bytes each) and 5 presses (27 bytes each)
    // put the first packet at exactly 800 bytes before adding the next.
    for n in 0..40 {
        install(&native, &mut log, n, if n < 5 { 181 } else { 345 }, 1);
    }
    for (n, expected) in [(40, [800].as_slice()), (41, &[819]), (42, &[819, 19])] {
        if n > 40 {
            install(&native, &mut log, n - 1, 345, 1);
        }
        let sizes: Vec<_> = sample(&native, &mut log)
            .iter()
            .map(|frame| read_tcp_packet(frame.as_slice()).unwrap().len() - 5)
            .collect();
        assert_eq!(sizes, expected);
    }
    if let Some(dir) = std::env::var_os("OXIDE_SYNC_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("batches.bin"), log).unwrap();
    }
    assert_ne!(placed, back, "team transfer changes order");
    assert_eq!(edited, restored, "JSON keeps live order");
    assert_ne!(restored, fresh, "native reopens in map order");
}
