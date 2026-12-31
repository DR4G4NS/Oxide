//! Byte-for-byte freight replays. CheckShipping replays the same inputs
//! using the stock buildings, payloads, sector statistics and universe.
mod air;
mod flight;
mod pending;
mod rates;
use super::{ducts::record, erekir_test_world, erekir_tile, sorter_config};
use crate::{
    engine::save_io::apply_msav_building_tail_revision,
    network::{
        buildings::{base, block_footprint, landing},
        codec::{read_tcp_packet, Writes},
        outbound::FrameEmit,
        protocol::LANDING_PAD_LANDED_PACKET_ID,
        simulation::campaign,
        world::DynamicWorld,
    },
    state::campaign::{Base, Campaign},
};
use std::{cell::RefCell, collections::HashMap};

const LIVE: &str = "serpulo-170";
const WEST: &str = "serpulo-64";
const EAST: &str = "serpulo-100";
const A: i32 = (6 << 16) | 8;
const B: i32 = (15 << 16) | 8;
const C: i32 = (24 << 16) | 8;

#[derive(Default)]
struct Arrivals(RefCell<Vec<i32>>);
impl FrameEmit for Arrivals {
    fn broadcast(&self, frame: Vec<u8>) {
        let body = read_tcp_packet(frame.as_slice()).unwrap();
        assert_eq!(body[0], LANDING_PAD_LANDED_PACKET_ID);
        self.0
            .borrow_mut()
            .push(i32::from_be_bytes(body[1..].try_into().unwrap()));
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        unreachable!()
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {
        unreachable!()
    }
}

fn sector(legacy: bool) -> DynamicWorld {
    let w = erekir_test_world();
    *w.game_state.map_name.write() = LIVE.into();
    let mut p = Campaign {
        active: Some(LIVE.to_owned()),
        legacy_pads: legacy,
        ..Default::default()
    };
    for (i, id) in [LIVE, WEST, EAST].iter().enumerate() {
        p.bases.insert(
            (*id).into(),
            Base {
                archive: Some(i as u64 + 1),
                has_core: true,
                capacity: 155,
                ..Default::default()
            },
        );
    }
    *w.game_state.extras.campaign.lock() = p;
    let mut rules = w.wave_rules.write();
    rules.planet = "serpulo".into();
    rules.env = crate::game::unit_types::RULES_ENV_DEFAULT;
    rules.details.sector = Some(LIVE.to_owned());
    rules.default_team = 1;
    drop(rules);
    w
}

fn reload(w: &DynamicWorld) {
    let mut p = w.game_state.extras.campaign.lock();
    let bytes = serde_json::to_vec(&*p).unwrap();
    let restored: Campaign = serde_json::from_slice(&bytes).unwrap();
    restored.validate().unwrap();
    *p = restored;
    drop(p);
    let mut launches = w.game_state.extras.launches.lock();
    let bytes = serde_json::to_vec(&*launches).unwrap();
    *launches = serde_json::from_slice(&bytes).unwrap();
}

fn launch(data: &mut Vec<u8>, legacy: bool) {
    let w = sector(legacy);
    let events = Arrivals::default();
    let mut pad = erekir_tile(A, 426, 0);
    pad.occupied = block_footprint(&w, A, 426).unwrap();
    pad.production_progress = 1199.;
    pad.power_stored = 1.;
    w.tiles.insert(A, pad);
    let power = HashMap::from([(A, 1.)]);
    data.write_i(A).unwrap();
    let mut launches = 0;
    for tick in 1..=3900 {
        if matches!(tick, 1 | 110 | 1500) {
            let dest = if tick == 110 { EAST } else { WEST };
            w.game_state
                .extras
                .campaign
                .lock()
                .set_destination(LIVE, dest)
                .unwrap();
        }
        campaign::advance(&w, 1.);
        if (tick - 1) % 1200 == 0 {
            w.tiles.get_mut(&A).unwrap().inventory = vec![(0, 70), (1, 30)];
            campaign::produced(&w, 1, 0, 0, 36);
            campaign::core_delta(&w, 1, 0, -30);
            campaign::produced(&w, 1, 0, 1, 95);
            campaign::core_delta(&w, 1, 1, 110);
            campaign::produced(&w, 2, 0, 0, 300);
            launches += 1;
        }
        landing::advance(&w, &events, 1., &power);
        if tick % 127 == 0 {
            reload(&w);
        }
        record(data, &w, A, tick);
        let p = w.game_state.extras.campaign.lock();
        for item in 0..2 {
            for rate in p.bases[LIVE].freight.rates(item) {
                data.write_f(rate).unwrap();
            }
            for key in [WEST, EAST] {
                data.write_i(p.bases[key].items[item]).unwrap();
            }
        }
        if tick == 120 {
            assert_eq!(p.bases[EAST].items[0], 0);
        }
        if tick == 121 {
            assert_eq!(p.bases[EAST].items[0], if legacy { 70 } else { 0 });
        }
    }
    let p = w.game_state.extras.campaign.lock();
    assert_eq!(p.bases[WEST].items[0], if legacy { 140 } else { 0 });
    assert_eq!(p.bases[EAST].items[0], if legacy { 140 } else { 0 });
    assert_eq!(launches, 4);
    assert!(p.bases[LIVE].freight.rates(0)[2] > 0.);
}

fn land(data: &mut Vec<u8>, legacy: bool) {
    let w = sector(legacy);
    let events = Arrivals::default();
    {
        let mut p = w.game_state.extras.campaign.lock();
        for (key, rate) in [(WEST, 15.), (EAST, 5.)] {
            p.set_destination(key, LIVE).unwrap();
            let donor = p.bases.get_mut(key).unwrap();
            donor.waves = key == EAST;
            donor.freight.source(0, 0., rate);
        }
    }
    for (pos, priority) in [(A, 80), (B, -44), (C, 12)] {
        let mut pad = erekir_tile(pos, 428, 0);
        pad.occupied = block_footprint(&w, pos, 428).unwrap();
        let mut bytes = vec![];
        bytes.write_s(0).unwrap();
        bytes.write_i(priority).unwrap();
        bytes.write_f(0.).unwrap();
        apply_msav_building_tail_revision(&mut pad, &bytes, 0).unwrap();
        w.tiles.insert(pos, pad);
        data.write_i(pos).unwrap();
        data.write_i(priority).unwrap();
    }
    let mut calls = vec![];
    let power = HashMap::new();
    for tick in 1..=2160 {
        campaign::advance(&w, 1.);
        for pos in [A, B, C] {
            let mut tile = w.tiles.get_mut(&pos).unwrap();
            if tick == 1 || tick % 500 == 0 {
                base::set_liquid(&mut tile, 0, 3000.);
            }
            if tick % 100 == 0 {
                tile.inventory.clear();
            }
            tile.config = if pos == B && (301..500).contains(&tick) {
                vec![0]
            } else {
                sorter_config(0)
            };
        }
        landing::advance(&w, &events, 1., &power);
        if tick % 127 == 0 || tick == 300 {
            reload(&w);
        }
        let calls_now = events.0.take();
        assert!(calls_now.len() <= 1);
        let called = calls_now.first().copied().unwrap_or(-1);
        data.write_i(called).unwrap();
        if called >= 0 {
            calls.push((tick, called));
        }
        for pos in [A, B, C] {
            record(data, &w, pos, tick);
        }
        let progress = w.game_state.extras.campaign.lock();
        let freight = &progress.bases[LIVE].freight;
        data.write_f(freight.timers[0]).unwrap();
        for rate in freight.rates(0) {
            data.write_f(rate).unwrap();
        }
    }
    eprintln!("landing calls: {calls:?}");
    if legacy {
        assert!(calls.is_empty());
    } else {
        assert!(calls.len() >= 6);
        assert_eq!(calls[0].1, C);
        assert!(calls.iter().any(|(_, id)| *id == B));
    }
}

fn turns(data: &mut Vec<u8>, legacy: bool) {
    use crate::network::{
        buildings::construction::sites,
        economy::{items_for_team, items_for_team_mut},
    };
    let w = sector(legacy);
    *w.game_state.core_health.write() = 6000.;
    *items_for_team_mut(&w, 1) = vec![0; 22];
    items_for_team_mut(&w, 1)[0] = 3860;
    for unlock in [false, true] {
        if unlock {
            w.game_state
                .extras
                .campaign
                .lock()
                .unlocked
                .insert("advanced-launch-pad".to_owned());
        }
        for id in 426..=429 {
            data.write_bool(sites::visible(&w, 1, id)).unwrap();
        }
    }
    {
        let mut p = w.game_state.extras.campaign.lock();
        p.set_destination(WEST, LIVE).unwrap();
        p.set_destination(EAST, WEST).unwrap();
        let west = p.bases.get_mut(WEST).unwrap();
        west.items[0] = 40;
        west.freight.source(0, -0.25, 0.6);
        let east = p.bases.get_mut(EAST).unwrap();
        east.items[0] = 5;
        east.freight.source(0, 1.3, 0.1);
        let mut frozen = Base {
            has_core: true,
            archive: Some(24),
            capacity: 100,
            ..Default::default()
        };
        frozen.freight.source(0, 2., 0.);
        p.bases.insert("erekir-10".into(), frozen);
    }
    for round in 1..=6 {
        w.game_state
            .extras
            .campaign
            .lock()
            .bases
            .get_mut(EAST)
            .unwrap()
            .waves = round < 3;
        for tick in 1..=7200 {
            campaign::advance(&w, 1.);
            if tick == 7199 {
                reload(&w);
            }
        }
        let n = items_for_team(&w, 1)[0];
        data.write_i(n).unwrap();
        let p = w.game_state.extras.campaign.lock();
        for key in [WEST, EAST, "erekir-10"] {
            data.write_i(p.bases[key].items[0]).unwrap();
            data.write_f(p.bases[key].freight.rates(0)[2]).unwrap();
        }
        assert_eq!(p.bases["erekir-10"].items[0], 0);
        if round == 6 {
            assert_eq!(p.bases[EAST].items[0], 155);
            assert_eq!(n, if legacy { 4000 } else { 3860 });
        }
    }
}

fn invasion_turns(data: &mut Vec<u8>) {
    use std::sync::atomic::Ordering::Relaxed;
    const IDS: [&str; 9] = [
        "serpulo-27",
        "serpulo-0",
        "serpulo-13",
        "serpulo-263",
        "serpulo-54",
        "serpulo-75",
        "serpulo-1",
        LIVE,
        "erekir-10",
    ];
    let w = sector(false);
    let state = &w.game_state;
    let progress = &state.extras.campaign;
    let mut campaign = Campaign {
        active: Some(IDS[0].into()),
        ..Default::default()
    };
    for (i, id) in IDS.iter().enumerate() {
        campaign.bases.insert(
            (*id).into(),
            Base {
                has_core: true,
                has_spawns: i != 6,
                was_captured: true,
                archive: Some(i as u64 + 1),
                wave: 15 + i as u32 * 3,
                win_wave: 30 - i as i32,
                ..Default::default()
            },
        );
    }
    *progress.lock() = campaign;
    state.wave.store(15, Relaxed);
    state.extras.destruction.lock().rand.set_seed(90112);
    {
        let mut rules = w.wave_rules.write();
        rules.details.sector = Some(IDS[0].into());
        rules.attack_mode = false;
        rules.waves_enabled = false;
        rules.win_wave = 30;
    }
    let mut live = 0;
    let mut archived = 0;
    for turn in 1..=420 {
        let mut p = progress.lock();
        p.settings.entry("serpulo".into()).or_default().invasions = !(111..=149).contains(&turn);
        if turn % 60 == 1 {
            for (id, b) in &mut p.bases {
                if b.invaded {
                    b.wave = b.win_wave as u32;
                    b.capture();
                    if id == IDS[0] {
                        state.wave.store(b.wave, Relaxed);
                        w.wave_rules.write().waves_enabled = false;
                    }
                }
            }
        }
        p.turn_time = 7199.;
        drop(p);
        if turn % 23 == 0 {
            reload(&w);
        }
        assert!(campaign::advance(&w, 1.));
        let p = progress.lock();
        let rules = w.wave_rules.read();
        let active = &p.bases[IDS[0]];
        assert_eq!(active.waves, rules.waves_enabled);
        assert_eq!(active.win_wave, rules.win_wave);
        assert_eq!(active.attack, rules.attack_mode);
        let broadcast = state.rules_dirty.swap(false, Relaxed);
        live += usize::from(broadcast);
        data.write_bool(broadcast).unwrap();
        for (i, &id) in IDS.iter().enumerate() {
            let b = &p.bases[id];
            data.write_i(b.minutes_captured as i32).unwrap();
            data.write_i(b.win_wave).unwrap();
            data.write_bool(b.waves).unwrap();
            data.write_bool(b.attack).unwrap();
            if i > 0 && b.invaded && b.minutes_captured > 0 {
                archived += 1;
            }
        }
        data.write_f(state.extras.destruction.lock().rand.next_float())
            .unwrap();
    }
    let p = progress.lock();
    assert!(live > 0 && archived > 0);
    assert_eq!(p.bases[IDS[8]].minutes_captured, 0);
    for id in &IDS[6..8] {
        assert_eq!(p.bases[*id].minutes_captured, 840);
    }
}

#[test]
fn sector_shipments_redirect_in_flight_and_share_import_timers_between_pads() {
    let mut data = vec![];
    for legacy in [true, false] {
        launch(&mut data, legacy);
        land(&mut data, legacy);
        turns(&mut data, legacy);
    }
    invasion_turns(&mut data);
    rates::write(&mut data);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::PathBuf::from(dir).join("shipping.bin"), data).unwrap();
    }
}
