//! A reservation is made during one building update. Its RPC targets a
//! tile in the next update and the original competitors rotate priorities.
use super::*;
use crate::network::buildings::construction::replacement;

const PADS: [i32; 3] = [A, B, C];
const TICKS: i32 = 401;

pub(super) fn place(world: &DynamicWorld, pos: i32, item: i16, rank: i32) {
    replacement::set_network_block(world, pos, 428, 1);
    let mut pad = world.tiles.get_mut(&pos).unwrap();
    assert_eq!(pad.block, 428);
    let mut raw = Vec::new();
    raw.write_s(item).unwrap();
    raw.write_i(rank).unwrap();
    raw.write_f(0.).unwrap();
    apply_msav_building_tail_revision(&mut pad, &raw, 0).unwrap();
    base::set_liquid(&mut pad, 0, 3000.);
}

fn edit(world: &DynamicWorld, pos: i32, change: u8) {
    match change {
        0 => {}
        1 => world.tiles.get_mut(&pos).unwrap().config = vec![0],
        2 => world.tiles.get_mut(&pos).unwrap().config = sorter_config(1),
        3 => {
            replacement::set_block(world, pos, 0, 0, 0).unwrap();
        }
        4 => {
            replacement::set_network_block(world, pos, 266, 1);
        }
        5..=7 => place(world, pos, i16::from(change) - 6, -300),
        8 => world.tiles.get_mut(&pos).unwrap().enabled = false,
        9 => base::set_liquid(&mut world.tiles.get_mut(&pos).unwrap(), 0, 0.),
        10 => {
            world.tiles.get_mut(&pos).unwrap().config = vec![0];
            replacement::set_block(world, pos, 0, 0, 0).unwrap();
        }
        11 => {
            world.tiles.get_mut(&pos).unwrap().config = sorter_config(1);
            place(world, pos, 0, -300);
        }
        12 | 13 => place(world, pos + 1, i16::from(change) - 12, -300),
        _ => unreachable!(),
    }
}

fn trial(data: &mut Vec<u8>, ranks: [i32; 3], at: usize, change: u8) {
    let w = sector(false);
    let events = Arrivals::default();
    let power = HashMap::new();
    {
        let mut progress = w.game_state.extras.campaign.lock();
        progress.set_destination(WEST, LIVE).unwrap();
        progress
            .bases
            .get_mut(WEST)
            .unwrap()
            .freight
            .source(0, 0., 1.);
        progress.freight().unwrap().timers[0] = 1.;
    }
    for (pos, rank) in PADS.into_iter().zip(ranks) {
        place(&w, pos, 0, rank);
        data.write_i(pos).unwrap();
        data.write_i(rank).unwrap();
    }
    data.write_b(at as u8).unwrap();
    data.write_b(change).unwrap();
    let mut notified = vec![];
    for tick in 1..=TICKS {
        campaign::advance(&w, 1.);
        if tick == 2 {
            edit(&w, PADS[at], change);
            reload(&w);
        }
        landing::advance(&w, &events, 1., &power);
        if tick == 1 {
            assert_eq!(
                w.game_state
                    .extras
                    .campaign
                    .lock()
                    .freight()
                    .unwrap()
                    .waiting
                    .len(),
                3
            );
            reload(&w);
        }
        let calls = events.0.take();
        assert!(calls.len() <= 1);
        notified.extend_from_slice(&calls);
        data.write_i(calls.first().copied().unwrap_or(-1)).unwrap();
        let timers = w
            .game_state
            .extras
            .campaign
            .lock()
            .freight()
            .unwrap()
            .timers;
        for &t in &timers[..2] {
            data.write_f(t).unwrap();
        }
        for mut pos in PADS {
            if tick >= 2 && change >= 12 && pos == PADS[at] {
                pos += 1;
            }
            let valid = w.tiles.get(&pos).is_some_and(|t| t.block == 428);
            data.write_bool(valid).unwrap();
            if valid {
                record(data, &w, pos, tick);
            }
        }
        if tick == 120 || tick == 360 {
            reload(&w);
        }
    }
    let cancelled = at == 0 && matches!(change, 1 | 2 | 10 | 11);
    let first = if cancelled {
        if ranks[1] < ranks[2] {
            B
        } else {
            C
        }
    } else {
        A
    };
    assert_eq!(notified[0], first, "edit={change} target={at}");
    let retry = at == 0 && matches!(change, 3..=5 | 7 | 13);
    assert_eq!(
        notified.len(),
        if retry { 2 } else { 1 },
        "edit={change} target={at}"
    );
}

#[test]
fn pending_arrivals_distinguish_a_removed_competitor_from_a_reconfigured_one() {
    let mut data = Vec::new();
    for ranks in [[-4, 177, 20], [16_777_217, 16_777_216, 16_777_222]] {
        for change in 0..=13 {
            for at in 0..if change == 0 { 1 } else { 3 } {
                trial(&mut data, ranks, at, change);
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(
            std::path::PathBuf::from(dir).join("landing-queue.bin"),
            data,
        )
        .unwrap();
    }
}
