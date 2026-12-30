//! A sector's first landing pad reads a lazy import table. When two
//! suppliers run dry during the same turn, their index relative to the
//! destination decides which change the destination can already see.
use super::*;
use crate::network::economy::items_for_team_mut;

const ORDER: [&str; 3] = [WEST, EAST, LIVE];
const LAST: i32 = 440;

pub(super) fn write(data: &mut Vec<u8>) {
    // Modern, legacy, then a live switch from legacy to modern.
    for mode in 0..3 {
        for destination in ORDER {
            for warm in [false, true] {
                for restart in [false, true] {
                    trial(data, mode, destination, warm, restart);
                }
            }
        }
    }
}

fn trial(data: &mut Vec<u8>, mode: i32, destination: &str, warm: bool, restart: bool) {
    let w = sector(mode != 0);
    let events = Arrivals::default();
    let power = HashMap::new();
    *w.game_state.core_health.write() = 6000.;
    *items_for_team_mut(&w, 1) = vec![0; 22];
    *w.game_state.map_name.write() = destination.into();
    w.wave_rules.write().details.sector = Some(destination.into());
    {
        let mut progress = w.game_state.extras.campaign.lock();
        progress.active = Some(destination.into());
        for (id, sent) in ORDER.into_iter().zip([10., 20., 30.]) {
            if id != destination {
                progress.set_destination(id, destination).unwrap();
                let donor = progress.bases.get_mut(id).unwrap();
                donor.items[0] = 75;
                donor.freight.source(0, -sent, sent);
            }
        }
    }
    let mut pad = erekir_tile(A, 428, 0);
    pad.occupied = block_footprint(&w, A, 428).unwrap();
    pad.config = sorter_config(0);
    base::set_liquid(&mut pad, 0, 3000.);
    let mut pad = Some(pad);
    data.write_i(A).unwrap();
    let mut arrivals = 0;
    for tick in 1..=LAST {
        {
            let mut progress = w.game_state.extras.campaign.lock();
            if tick == 2 || tick == LAST {
                progress.turn_time = crate::state::campaign::shipping::TURN - 1.;
            }
            if tick == 4 {
                if restart {
                    progress.restart_freight(true);
                }
                if mode == 2 {
                    progress.legacy_pads = false;
                }
            }
        }
        campaign::advance(&w, 1.);
        if tick == 1 && !warm {
            continue;
        }
        if let Some(first) = pad.take() {
            w.tiles.insert(A, first);
        }
        landing::advance(&w, &events, 1., &power);
        record(data, &w, A, tick);
        let calls = events.0.take();
        assert!(calls.len() <= 1);
        arrivals += calls.len();
        data.write_i(calls.first().copied().unwrap_or(-1)).unwrap();
        let mut progress = w.game_state.extras.campaign.lock();
        let rate = progress.imports()[0];
        data.write_f(rate).unwrap();
        data.write_f(progress.freight().unwrap().timers[0]).unwrap();
        for id in ORDER {
            let b = &progress.bases[id];
            data.write_f(b.freight.rates(0)[2]).unwrap();
        }
        drop(progress);
        if matches!(tick, 2 | 3 | 127 | 250 | 439) {
            reload(&w);
        }
    }
    let delayed = mode == 2 && warm && !restart && destination != LIVE;
    assert_eq!(
        arrivals,
        usize::from(mode == 0 || delayed),
        "mode={mode} dest={destination} warm={warm} restart={restart}"
    );
}
