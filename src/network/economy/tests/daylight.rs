//! Compare the campaign clock, surface rotation and both sizes of solar panel.
use super::{erekir_test_world, erekir_tile};
use crate::{
    game::{campaign::grid::CELLS, content::block_stats},
    network::{
        buildings::{construction::block_footprint, snapshot::encode_dynamic_tile_sync},
        codec::{read_tcp_packet, Writes},
        economy::generators::Run,
        simulation::{campaign, power::simulate_generators},
        wire::{encode::encode_state_snapshot_for, encode_block_snapshot},
        world::DynamicWorld,
    },
    state::campaign::Campaign,
};
use std::collections::HashMap;

fn select_orbit(w: &DynamicWorld, sector: &str, seconds: f32, data: &mut Vec<u8>) {
    let mut r = w.wave_rules.write();
    let (planet, index) = crate::game::campaign::playable(sector).unwrap();
    r.details.sector = Some(sector.to_owned());
    r.planet = planet.to_owned();
    r.lighting = true;
    r.ambient_light = Some([0.1, 0.2, 0.3, 0.375]);
    r.solar_multiplier = 1.25;
    drop(r);
    let mut c = w.game_state.extras.campaign.lock();
    c.seconds = seconds as i32;
    c.fraction = seconds.fract();
    data.write_bool(planet == "erekir").unwrap();
    data.write_s(index as i16).unwrap();
    data.write_f(seconds).unwrap();
}

fn advance(w: &DynamicWorld, dt: f32, data: &mut Vec<u8>) {
    data.write_f(dt).unwrap();
    assert!(campaign::advance(w, dt));
    let r = w.wave_rules.read();
    let color = r.ambient_light.unwrap();
    assert_eq!(color[..3], [0.1, 0.2, 0.3]);
    data.write_bool(r.lighting).unwrap();
    data.write_f(color[3]).unwrap();
    drop(r);
    let c = w.game_state.extras.campaign.lock();
    data.write_f(c.seconds as f32 + c.fraction).unwrap();
    assert!(!w
        .game_state
        .rules_dirty
        .load(std::sync::atomic::Ordering::Relaxed));
}

#[test]
fn planet_light_drives_solar_panels_and_snapshot_seconds_across_sector_reloads() {
    let w = erekir_test_world();
    let mut data = vec![];
    data.write_utf(include_str!("../../../game/sunlight.tsv"))
        .unwrap();
    for cell in CELLS.iter() {
        for (n, t) in [
            0., 0.99, 197., 359.5, 720., 1439.9688, 86400., 433061., 16777216.,
        ]
        .into_iter()
        .enumerate()
        {
            select_orbit(&w, cell.id, t, &mut data);
            advance(&w, [1., 0.75, 2.25][n % 3], &mut data);
        }
    }
    let key = (16 << 16) | 16;
    let power = HashMap::new();
    for (i, id) in [
        "serpulo-170",
        "serpulo-64",
        "serpulo-0",
        "serpulo-22",
        "serpulo-245",
        "erekir-10",
    ]
    .iter()
    .enumerate()
    {
        let block = 313 + (i % 2) as i16;
        let w = erekir_test_world();
        let mut tile = erekir_tile(key, block, 0);
        tile.occupied = block_footprint(&w, key, block).unwrap();
        w.tiles.insert(key, tile);
        campaign::test_base(&w, id);
        select_orbit(&w, id, i as f32 * 373.25, &mut data);
        data.write_s(block).unwrap();
        let mut first = None;
        let mut changed = false;
        for tick in 1..=960 {
            let dt = [1., 0.5, 0.75, 1.25, 1.5][tick % 5];
            advance(&w, dt, &mut data);
            simulate_generators(&w, dt);
            let t = w.tiles.get(&key).unwrap().clone();
            let production = Run::get(&t).unwrap().production;
            data.write_f(block_stats(block).power_production * production)
                .unwrap();
            changed |= *first.get_or_insert(production) != production;
            if tick % 3 == 0 {
                let packet = encode_state_snapshot_for(&w.game_state, Some(&w)).unwrap();
                assert_eq!(
                    &packet[14..18],
                    &w.game_state.extras.campaign.lock().seconds.to_be_bytes()
                );
                data.write_s(packet.len() as i16).unwrap();
                data.extend(packet);
            }
            if tick % 360 == 0 {
                let packet = encode_block_snapshot(&w, &t, &power).unwrap().unwrap();
                let mut body = vec![];
                encode_dynamic_tile_sync(&mut body, &t, &power, Some(&w)).unwrap();
                assert_eq!(&read_tcp_packet(packet.as_slice()).unwrap()[11..], body);
                data.write_s(body.len() as i16).unwrap();
                data.extend(body);
            }
            if tick == 481 {
                let mut guard = w.game_state.extras.campaign.lock();
                let restored: Campaign =
                    serde_json::from_slice(&serde_json::to_vec(&*guard).unwrap()).unwrap();
                restored.validate().unwrap();
                assert_eq!(*guard, restored);
                *guard = restored;
            }
        }
        if i == 0 || i == 5 {
            assert!(!changed);
        } else if i == 1 {
            assert!(changed);
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_GENERATOR_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("daylight.bin"), data).unwrap();
    }
}
