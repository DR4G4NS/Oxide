//! A single free slot is observable on the losing lines even when the
//! inventory and objective count at the receiving core are identical.
use super::{
    super::{ducts::record, sorter_config},
    erekir_test_world,
    routes::place,
};
use crate::network::{
    codec::Writes,
    core_inventory::core_item_capacity,
    economy::{inventory_add, inventory_count},
    outbound::NOOP,
    simulation::{campaign, frame},
};

const HOME: &str = "serpulo-170";
const CENTER: i32 = (20 << 16) | 20;
const EAST: i32 = 1 << 16;
const SITES: [i32; 6] = [
    CENTER - 3 * EAST,
    CENTER - 2 * EAST,
    CENTER + 3,
    CENTER + 2,
    CENTER + 2 * EAST,
    CENTER - 3,
];
const ORDERS: [[usize; 6]; 3] = [[0, 1, 2, 3, 4, 5], [5, 4, 3, 2, 1, 0], [1, 3, 5, 2, 0, 4]];

fn race(data: &mut Vec<u8>, layout: usize, item: i16) -> [i32; 4] {
    let mut w = erekir_test_world();
    campaign::test_base(&w, HOME);
    w.floors.fill(33);
    for y in [17, 18] {
        for x in [20, 21] {
            w.overlays[y * 40 + x] = 167;
        }
    }
    {
        let mut r = w.wave_rules.write();
        r.can_game_over = false;
        r.waves_enabled = false;
        r.attack_mode = false;
    }
    place(&w, CENTER, 339, 1);
    let blocks = [412, 258, 412, 272, 412, if item == 0 { 325 } else { 181 }];
    for (order, i) in ORDERS[layout].into_iter().enumerate() {
        let p = SITES[i];
        place(&w, p, blocks[i], order as u64 + 2);
        if i == 3 {
            w.tiles.get_mut(&p).unwrap().rotation = 3;
        }
    }
    let cap = core_item_capacity(&w, 1);
    let index = item as usize;
    *w.game_state.core_items.write() = vec![0; 22];
    w.game_state.core_items.write()[index] = cap - 1;
    data.write_b(layout as u8).unwrap();
    data.write_s(item).unwrap();
    data.write_i(cap).unwrap();
    let mut health = std::collections::HashMap::new();
    let mut totals = [0; 4];
    for tick in 1..=600 {
        for (i, on) in [
            (0, !(115..=255).contains(&tick)),
            (2, true),
            (4, tick % 59 < 17),
        ] {
            w.tiles.get_mut(&SITES[i]).unwrap().config =
                if on { sorter_config(item) } else { vec![0] };
        }
        if item == 3 {
            let mut t = w.tiles.get_mut(&SITES[5]).unwrap();
            let n = inventory_count(&t.inventory, 5);
            inventory_add(&mut t.inventory, 5, 8 - n);
        }
        w.wave_rules.write().core_incinerates = (171..=260).contains(&tick);
        match tick {
            351 => w.game_state.core_items.write()[index] = cap - 120,
            473 => w.game_state.core_items.write()[index] = cap,
            _ if tick % 13 == 0 => w.game_state.core_items.write()[index] -= 1,
            _ => {}
        }
        let dt = w.game_state.simulation_time.advance(1.);
        frame::update(&w, &NOOP, dt, &mut health);
        let received = w
            .game_state
            .game_stats
            .read()
            .core_item_count
            .iter()
            .find(|&&(key, _)| key == item)
            .map_or(0, |&(_, n)| n as i32);
        let stock = w.game_state.core_items.read()[index];
        assert!((0..=cap).contains(&stock));
        data.write_i(stock).unwrap();
        data.write_i(received).unwrap();
        campaign::record_deltas(&w, data, item);
        let belt = w.tiles.get(&SITES[1]).unwrap().conveyor_items.len() as i32;
        let duct = w.tiles.get(&SITES[3]).unwrap().stored_amount;
        let made = {
            let t = w.tiles.get(&SITES[5]).unwrap();
            if t.stored_item == item {
                t.stored_amount
            } else {
                inventory_count(&t.inventory, item)
            }
        };
        for count in [belt, duct, made] {
            data.write_i(count).unwrap();
        }
        totals[0] = received;
        totals[1] += belt;
        totals[2] += duct;
        totals[3] += made;
        if tick % 120 == 0 {
            for p in SITES {
                record(data, &w, p, tick);
            }
            for rate in w
                .game_state
                .extras
                .campaign
                .lock()
                .freight()
                .unwrap()
                .rates(index)
            {
                data.write_f(rate).unwrap();
            }
        }
    }
    let departure = campaign::snapshot(&w);
    data.write_i(departure.bases[HOME].amount(index)).unwrap();
    totals
}

#[test]
fn competing_lines_share_the_last_core_slot_before_sector_departure() {
    let mut data = Vec::new();
    // Objective receipts, then cumulative item-ticks retained by the
    // belt, duct and producer in each construction order.
    for (item, expected) in [
        (
            0,
            [
                [225, 1296, 529, 64],
                [228, 1456, 600, 64],
                [225, 1306, 600, 80],
            ],
        ),
        (
            3,
            [
                [227, 1296, 530, 185],
                [229, 1456, 600, 140],
                [228, 1306, 600, 231],
            ],
        ),
    ] {
        for (layout, counts) in expected.into_iter().enumerate() {
            assert_eq!(
                race(&mut data, layout, item),
                counts,
                "item={item} order={layout}"
            );
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(
            std::path::PathBuf::from(dir).join("core-contention.bin"),
            data,
        )
        .unwrap();
    }
}
