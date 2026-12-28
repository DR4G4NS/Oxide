//! Serialized payloads are distinct from a sector's export statistics.
use super::*;
use crate::engine::{
    msav_roundtrip::{apply_msav_entities, save_msav_world},
    save_io::network_world_entities,
    world_stream::msav_entity_data,
};
use crate::network::{
    outbound::NOOP,
    wire::persistence::{load_tiles, persist_tiles},
};

fn launch(w: &DynamicWorld, team: u8) {
    let mut pad = erekir_tile(A, 426, 0);
    pad.team = team;
    pad.occupied = block_footprint(w, A, 426).unwrap();
    pad.production_progress = 1199.;
    pad.inventory = vec![(1, 45), (0, 55)];
    pad.power_stored = 1.;
    w.tiles.insert(A, pad);
    landing::advance(w, &NOOP, 1., &HashMap::from([(A, 1.)]));
    assert_eq!(w.game_state.extras.launches.lock().len(), 1);
}

fn checkpoint(w: &DynamicWorld) {
    let path = std::path::PathBuf::from(format!("target/flight-{}.json", std::process::id()));
    let rules = crate::engine::msav_roundtrip::rules_json_from_world(w);
    persist_tiles(
        &path,
        &w.tiles,
        &w.game_state,
        &w.enemies,
        &w.base_buildings,
        &w.player_profiles,
        &w.building_commands,
        &w.unit_orders,
        &w.team_build_plans.read(),
        w,
        &w.logic_flags,
        &w.puddles,
        rules,
    )
    .unwrap();
    let size = Some((w.width, w.height));
    let saved = load_tiles(&path, size).unwrap();
    let mut live = w.game_state.extras.launches.lock();
    assert_eq!(*live, saved.launches);
    *live = saved.launches;
    drop(live);
    let mut json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    json["launches"][0]["cargo"][0][0] = 99.into();
    std::fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
    assert!(load_tiles(&path, size).is_err());
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn launch_payload_world_stream_and_save_reload_share_cargo_and_expiry() {
    let mut bytes = vec![];
    for legacy in [true, false] {
        for case in 0..6 {
            let w = sector(legacy);
            let extras = &w.game_state.extras;
            if case != 3 {
                extras.campaign.lock().set_destination(LIVE, WEST).unwrap();
            }
            extras.destruction.lock().rand.set_seed(4400 + case);
            for t in 1..=192 {
                *w.game_state.simulation_time.write() = t as f32;
                campaign::advance(&w, 1.);
                if t == 1 {
                    launch(&w, if case == 4 { 2 } else { 1 });
                }
                if matches!(t, 1 | 96) {
                    for item in [0, 1] {
                        campaign::produced(&w, 1, 0, item, 120);
                    }
                }
                if t == 32 {
                    // The archive is written before the previous map
                    // unloads. Both deserialize the same entity sequence.
                    let msav = save_msav_world(&w).unwrap();
                    let section = msav_entity_data(&msav).unwrap().0;
                    let net = network_world_entities(&w, 1).unwrap();
                    assert_eq!(section.bytes, net);
                    bytes.write_i(net.len() as i32).unwrap();
                    bytes.extend_from_slice(&net);
                    if case == 0 {
                        checkpoint(&w);
                    }
                    if matches!(case, 1 | 2 | 5) {
                        let pending = std::mem::take(&mut *extras.launches.lock());
                        if case != 5 {
                            extras.campaign.lock().settle_launches(1, &pending);
                        }
                        apply_msav_entities(&w, &msav).unwrap();
                        assert_eq!(net, network_world_entities(&w, 1).unwrap());
                        if case == 2 {
                            extras.campaign.lock().set_destination(LIVE, EAST).unwrap();
                        }
                    }
                }
                bytes.write_i(extras.launches.lock().len() as i32).unwrap();
                let p = extras.campaign.lock();
                for i in 0..2 {
                    for key in [WEST, EAST] {
                        bytes.write_i(p.bases[key].items[i]).unwrap();
                    }
                    bytes.write_f(p.bases[LIVE].freight.rates(i)[2]).unwrap();
                }
                drop(p);
                bytes
                    .write_l(extras.destruction.lock().rand.clone().next_long())
                    .unwrap();
            }
            assert!(extras.launches.lock().is_empty());
            let p = extras.campaign.lock();
            let west = if !legacy || matches!(case, 3 | 4) {
                0
            } else if case == 1 {
                110
            } else {
                55
            };
            assert_eq!(p.bases[WEST].items[0], west);
            assert_eq!(
                p.bases[EAST].items[0],
                if legacy && case == 2 { 55 } else { 0 }
            );
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("pods.bin"), bytes).unwrap();
    }
}
