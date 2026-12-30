use super::{erekir_test_world, erekir_tile, production_reload, write_heat_sensor};
use crate::{
    engine::save_io::write_msav_building_chunk_for_version,
    game::content::block_stats,
    network::{
        buildings::{
            construction::block_footprint, router::proximity, snapshot::encode_dynamic_tile_sync,
        },
        codec::{read_tcp_packet, Reads, Writes},
        economy::{heat, simulate_heat_network},
        wire::encode_block_snapshot,
        world::{DynamicTile, DynamicWorld},
    },
};
use std::{collections::HashMap, io::Read, path::PathBuf};

#[derive(Clone, Copy)]
struct Site(i16, i32, i32, u8);
impl Site {
    fn key(self) -> i32 {
        (self.1 << 16) | self.2
    }
}

fn connect(w: &DynamicWorld, sites: &[Site], input: &mut Option<&[u8]>) {
    *w.strategy.heat.lock() = Default::default();
    if let Some(data) = input {
        let ids: HashMap<_, _> = sites
            .iter()
            .map(|s| (s.key(), data.read_i().unwrap()))
            .collect();
        for &s in sites {
            let tile = w.tiles.get(&s.key()).unwrap().clone();
            let order = proximity::ordered_with(w, &tile, None, |id| ids[&id.position]);
            let expected: Vec<_> = (0..data.read_b().unwrap())
                .map(|_| data.read_i().unwrap())
                .collect();
            assert_eq!(order, expected, "order at {},{}", s.1, s.2);
            w.strategy.heat.lock().replace(tile.identity(), order);
        }
    } else {
        let tiles: Vec<_> = sites
            .iter()
            .map(|s| w.tiles.remove(&s.key()).unwrap().1)
            .collect();
        for tile in tiles {
            let (p, b, team) = (tile.position, tile.block, tile.team);
            w.tiles.insert(p, tile);
            proximity::changed(w, p, b, Some(team));
        }
    }
}

#[test]
fn thermal_routes_follow_rotation_partial_overlap_reverse_order_and_cycles() {
    // Three consumers share a split route. Other arrangements exercise
    // mismatched contact widths, a closed path, and a blocked face.
    let cases = [
        vec![
            Site(203, 11, 15, 0),
            Site(206, 14, 16, 0),
            Site(208, 17, 16, 0),
            Site(201, 20, 16, 0),
            Site(201, 17, 19, 0),
            Site(201, 17, 13, 0),
        ],
        vec![
            Site(418, 9, 16, 0),
            Site(207, 10, 15, 0),
            Site(206, 13, 16, 0),
            Site(208, 16, 16, 0),
            Site(201, 19, 16, 0),
            Site(201, 16, 13, 0),
        ],
        vec![
            Site(203, 11, 14, 0),
            Site(206, 14, 14, 0),
            Site(208, 17, 14, 1),
            Site(206, 17, 17, 2),
            Site(206, 14, 17, 3),
            Site(201, 20, 14, 0),
        ],
        vec![
            Site(203, 14, 10, 1),
            Site(207, 15, 12, 1),
            Site(201, 16, 15, 0),
        ],
        vec![Site(203, 15, 16, 2), Site(201, 18, 16, 0)],
        vec![
            Site(203, 14, 12, 1),
            Site(206, 14, 15, 2),
            Site(201, 11, 15, 0),
            Site(203, 10, 17, 3),
        ],
    ];
    let observed = std::env::var_os("OXIDE_HEAT_READBACK")
        .map(|d| std::fs::read(PathBuf::from(d).join("thermal.bin")).unwrap());
    let mut oracle = observed.as_deref();
    let mut trace = vec![];
    let mut counts = [0; 4];
    for (case, sites) in cases.into_iter().enumerate() {
        let trials = if case == 2 && oracle.is_some() { 5 } else { 1 };
        for reversed in [false, true]
            .into_iter()
            .flat_map(|r| std::iter::repeat_n(r, trials))
        {
            counts[0] += 1;
            let mut w = erekir_test_world();
            w.core_position = (39 << 16) | 39;
            *w.game_state.core_health.write() = 0.;
            let mut sites = sites.clone();
            if reversed {
                sites.reverse();
            }
            trace.write_b(sites.len() as u8).unwrap();
            for (i, &s) in sites.iter().enumerate() {
                let mut t = erekir_tile(s.key(), s.0, s.3);
                t.generation = i as u64 + 1;
                t.occupied = block_footprint(&w, s.key(), s.0).unwrap();
                for &p in &t.occupied {
                    assert!(
                        w.tile_footprint.insert(p, s.key()).is_none(),
                        "overlap at {p}"
                    );
                }
                trace.write_s(s.0).unwrap();
                trace.write_i(s.key()).unwrap();
                trace.write_b(s.3).unwrap();
                w.tiles.insert(s.key(), t);
            }
            connect(&w, &sites, &mut oracle);
            let mut max = 0f32;
            for tick in 1..=600 {
                counts[1] += 1;
                let delta = if reversed {
                    match tick % 9 {
                        2 => 0.25,
                        4 => 1.5,
                        _ => 1.,
                    }
                } else {
                    1.
                };
                trace.write_f(delta).unwrap();
                let mut power = HashMap::new();
                for &s in &sites {
                    let enabled = match s.0 {
                        203 | 418 => !(263..=309).contains(&tick),
                        206..=208 => !(120..=159).contains(&tick),
                        _ => !(421..=446).contains(&tick),
                    };
                    let status = if s.0 == 203 && (41..=87).contains(&(tick % 168)) {
                        0.625
                    } else {
                        1.
                    };
                    trace.write_bool(enabled).unwrap();
                    trace.write_f(status).unwrap();
                    w.tiles.get_mut(&s.key()).unwrap().enabled = enabled;
                    if block_stats(s.0).has_power {
                        power.insert(s.key(), status);
                    }
                }
                simulate_heat_network(&w, delta, &power);
                for &s in &sites {
                    let mut t = w.tiles.get(&s.key()).unwrap().clone();
                    assert!(t.valid_building_data());
                    let heat = heat::sense(&t);
                    if s.0 == 201 {
                        max = max.max(heat);
                    }
                    write_heat_sensor(&w, s.key(), &mut trace);
                    let mut body = Vec::new();
                    encode_dynamic_tile_sync(&mut body, &t, &power, Some(&w)).unwrap();
                    trace.write_s(body.len() as i16).unwrap();
                    trace.extend_from_slice(&body);
                    if let Some(data) = &mut oracle {
                        let expected = data.read_f().unwrap();
                        let mut bytes = vec![0; data.read_us().unwrap() as usize];
                        data.read_exact(&mut bytes).unwrap();
                        assert_eq!(
                            heat, expected,
                            "case {case} reverse {reversed} tick {tick} at {},{}",
                            s.1, s.2
                        );
                        assert_eq!(
                            body, bytes,
                            "case {case} reverse {reversed} tick {tick} at {},{}",
                            s.1, s.2
                        );
                    }
                    if tick % 120 == 0 {
                        counts[2] += 1;
                        let packet = encode_block_snapshot(&w, &t, &power).unwrap().unwrap();
                        assert_eq!(&read_tcp_packet(packet.as_slice()).unwrap()[11..], body);
                        let chunk = write_msav_building_chunk_for_version(&t, 13).unwrap();
                        assert_eq!(&chunk[5..], body);
                        t = serde_json::from_slice(&serde_json::to_vec(&t).unwrap()).unwrap();
                        if tick == 480 {
                            counts[3] += 1;
                            let saved = production_reload(s.0, &chunk);
                            t = DynamicTile {
                                generation: t.generation,
                                position: s.key(),
                                occupied: t.occupied,
                                ..saved
                            };
                        }
                        w.tiles.insert(s.key(), t);
                    }
                }
                if tick == 480 {
                    connect(&w, &sites, &mut oracle);
                }
            }
            if case == 2 {
                assert!((0. ..=1.).contains(&max), "cycle amplified heat {max}");
            } else if case == 4 {
                assert_eq!(max, 0.);
            } else {
                assert!(max > 0., "case {case}, reverse={reversed}");
            }
        }
    }
    assert_eq!(
        counts,
        if oracle.is_some() {
            [20, 12000, 510, 102]
        } else {
            [12, 7200, 270, 54]
        }
    );
    if let Some(data) = oracle {
        assert!(data.is_empty(), "trailing heat data");
    } else if let Ok(dir) = std::env::var("OXIDE_HEAT_FIXTURES") {
        std::fs::write(format!("{dir}/heat.bin"), trace).unwrap();
    }
}

#[test]
fn a_mid_turn_edit_keeps_the_latch_only_on_the_original_conductor() {
    use crate::network::{
        buildings::placement::{attach_building_to_world, remove_building_from_world},
        outbound::NOOP,
    };
    let w = erekir_test_world();
    let source = Site(418, 9, 16, 0);
    let relay = Site(207, 10, 15, 0);
    let place = |site: Site, generation: u64| {
        let mut t = erekir_tile(site.key(), site.0, site.3);
        t.generation = generation;
        attach_building_to_world(&w, t, site.key()).unwrap();
    };
    place(source, 1);
    place(relay, 2);
    let mut turns = heat::Turns::default();
    let mut step = |site: Site| {
        let tile = w.tiles.get(&site.key()).unwrap().clone();
        turns.update(&w, &NOOP, tile, 1., 1.);
        heat::sense(&w.tiles.get(&site.key()).unwrap())
    };
    // This relay has already sampled the cold source. A remote edit
    // changes the adjacency index but leaves its update ID alone.
    assert_eq!(step(relay), 0.);
    assert_eq!(step(source), 1000.);
    place(Site(418, 23, 23, 0), 3);
    assert_eq!(step(relay), 0.);
    assert!(remove_building_from_world(&w, relay.key()).is_some());
    place(relay, 4);
    assert_eq!(step(relay), 1000.);
}

mod restart;

mod turrets;
