//! Replay the two sandbox sources inside an authored campaign map.
use super::{ducts::record, erekir_test_world, erekir_tile};
use crate::engine::save_io::write_msav_building_chunk_for_version;
use crate::network::{
    buildings::sandbox::SandboxSystem,
    codec::Writes,
    economy::{accept_logistics_item_from, simulate_overdrives, update_liquid_network},
    outbound::NOOP,
    simulation::campaign,
};
use std::collections::HashMap;

const ITEM: i32 = (10 << 16) | 8;
const WATER: i32 = (10 << 16) | 16;
const EAST: i32 = 1 << 16;
const LIVE: &str = "serpulo-170";

#[test]
fn configured_sources_keep_transient_stocks_and_production_while_voids_close() {
    let mut bytes = Vec::new();
    for layout in 0..3 {
        let w = erekir_test_world();
        campaign::test_base(&w, LIVE);
        for (p, block) in [
            (ITEM, 412),
            (WATER, 414),
            (ITEM + EAST, 413),
            (WATER + EAST, 415),
        ] {
            if layout == 0 && p >> 16 == 11 {
                continue;
            }
            let mut tile = erekir_tile(p, block, 0);
            tile.occupied = vec![p];
            w.tiles.insert(p, tile);
        }
        let mut taken = 0;
        let mut n = 0;
        for tick in 1..=720 {
            let dt = if layout == 2 {
                [0.25, 0.75, 1., 2., 1.][(tick % 5) as usize]
            } else {
                1.
            };
            let enabled = !(80..140).contains(&tick);
            let sink = layout == 1 || !(310..560).contains(&tick);
            let selection = match tick {
                1..=222 => Some(0),
                223..=451 => Some(1),
                452..=499 => None,
                _ => Some(0),
            };
            for (p, kind) in [(ITEM, 0), (WATER, 4)] {
                if layout != 0 {
                    w.tiles.get_mut(&(p + EAST)).unwrap().enabled = sink;
                }
                let mut source = w.tiles.get_mut(&p).unwrap();
                source.enabled = enabled;
                source.config = selection.map_or_else(|| vec![0], |id| vec![5, kind, 0, id]);
                match tick {
                    163 => source.modifiers.apply_boost(1.75, 35.),
                    520 => source.modifiers.apply_slowdown(0.375, 44.),
                    _ => {}
                }
            }
            bytes.write_f(dt).unwrap();
            *w.game_state.simulation_time.write() += dt;
            campaign::advance(&w, dt);
            SandboxSystem::tick(&w, dt, |world, pos, item, from| {
                let accepted = accept_logistics_item_from(world, pos, item, from, 0);
                n += 1;
                if accepted {
                    taken += 1;
                }
                accepted
            });
            simulate_overdrives(&w, dt, &HashMap::new());
            update_liquid_network(&w, &NOOP, dt, &HashMap::new());
            for p in [ITEM, WATER] {
                let start = bytes.len();
                record(&mut bytes, &w, p, tick);
                if tick % 120 == 0 {
                    let source = w.tiles.get(&p).unwrap().clone();
                    let chunk = write_msav_building_chunk_for_version(&source, 13).unwrap();
                    assert_eq!(&chunk[5..], &bytes[start + 4..]);
                    if p == WATER && tick == 360 {
                        assert_eq!(source.liquid_inventory.len(), 2);
                    }
                }
            }
            bytes
                .write_f(w.tiles.get(&ITEM).unwrap().transport_progress)
                .unwrap();
            let progress = w.game_state.extras.campaign.lock();
            let f = &progress.bases[LIVE].freight;
            for i in 0..2 {
                bytes.write_i(f.production_delta(i)).unwrap();
                bytes.write_f(f.rates(i)[1]).unwrap();
            }
        }
        assert_eq!((n, taken), [(0, 0), (1017, 1017), (1017, 723)][layout]);
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("sources.bin"), bytes).unwrap();
    }
}
