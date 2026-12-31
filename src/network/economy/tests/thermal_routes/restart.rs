//! A four-relay loop has two different second turns depending on which
//! neighbour of the first redirector joined first. Keep building updates
//! in a fixed order while changing the order of the links.
use super::*;
use crate::{
    compat_target::SimulationVersion,
    engine::msav_roundtrip::{load_msav_world_for, save_msav_world},
    network::wire::persistence::{
        load_tiles,
        tile_tests::{checkpoint, restarted},
    },
};
use std::sync::Arc;

const LOOP: [Site; 6] = [
    Site(203, 11, 14, 0),
    Site(206, 14, 14, 0),
    Site(208, 17, 14, 1),
    Site(206, 17, 17, 2),
    Site(206, 14, 17, 3),
    Site(201, 20, 14, 0),
];

fn placed(version: SimulationVersion, sites: &[Site]) -> (Arc<DynamicWorld>, Vec<u8>) {
    let mut base = erekir_test_world();
    base.floors.fill(33);
    let native = save_msav_world(&base).unwrap();
    let w = load_msav_world_for(&native, "thermal", version).unwrap();
    for (i, site) in sites.iter().enumerate() {
        let mut t = erekir_tile(site.key(), site.0, site.3);
        t.generation = i as u64 + 1;
        t.health = crate::game::content::block_health(t.block);
        t.occupied = block_footprint(&w, t.position, t.block).unwrap();
        for &p in &t.occupied {
            w.tile_footprint.insert(p, t.position);
        }
        w.tiles.insert(t.position, t);
    }
    (w, native)
}

fn setup(version: SimulationVersion, early: bool) -> (Arc<DynamicWorld>, Vec<u8>) {
    let (w, native) = placed(version, &LOOP);
    let mut links = LOOP;
    if early {
        links.swap(2, 4);
    }
    connect(&w, &links, &mut None);
    (w, native)
}

fn turn(w: &DynamicWorld) -> [f32; 6] {
    w.game_state.simulation_time.advance(1.);
    simulate_heat_network(w, 1., &HashMap::from([(LOOP[0].key(), 1.)]));
    LOOP.map(|s| heat::sense(&w.tiles.get(&s.key()).unwrap()))
}

#[test]
fn read_order_and_partial_return_paths_survive_json_startup() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        for early in [false, true] {
            let (live, native) = setup(version, early);
            let first = turn(&live);
            assert_eq!(first[1], 0.15);
            assert_eq!(first[2], 0.);
            let mut saved = restarted(&live, "one pass", &native);
            for tick in 2..=124 {
                if matches!(tick, 37 | 83) {
                    for w in [live.as_ref(), &saved] {
                        w.tiles.get_mut(&LOOP[3].key()).unwrap().enabled = tick == 83;
                    }
                }
                let expected = turn(&live);
                if tick == 2 {
                    assert_eq!(expected[2], if early { 0.15 } else { 0. }, "early={early}");
                }
                assert_eq!(
                    turn(&saved),
                    expected,
                    "{} early={early} tick={tick}",
                    version.name()
                );
                if matches!(tick, 2 | 3 | 38 | 65 | 82 | 84) {
                    saved = restarted(&saved, "loop", &native);
                }
            }
        }
    }
}

#[test]
fn contact_checkpoints_reject_bad_edges_and_cycles_but_accept_legacy_inputs() {
    use serde_json::{json, Value};
    use std::fs;
    let (w, _) = setup(SimulationVersion::Current, true);
    turn(&w);
    turn(&w);
    let path = checkpoint(&w);
    let mut raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let read = |data: &Value| {
        fs::write(&path, serde_json::to_vec(data).unwrap()).unwrap();
        load_tiles(&path, Some((w.width, w.height)))
    };
    assert!(read(&raw).is_ok());
    let record = &raw["terrain"]["heat"];
    let sites = record["sites"].as_array().unwrap();
    assert_eq!(sites.len(), LOOP.len());
    let relay = sites
        .iter()
        .position(|r| r["pos"] == LOOP[1].key())
        .unwrap();
    let reject = |edit: &dyn Fn(&mut Value)| {
        let mut bad = raw.clone();
        edit(&mut bad["terrain"]["heat"]);
        match read(&bad) {
            Ok(_) => panic!("corrupt thermal contacts accepted"),
            Err(e) => assert_eq!(e.to_string(), "invalid thermal contacts"),
        }
    };
    reject(&|g| g["sites"][relay]["age"] = json!(u64::MAX));
    reject(&|g| g["sites"][relay]["root"] = json!(u32::MAX));
    reject(&|g| g["sites"][0] = sites[1].clone());
    reject(&|g| g["sites"][relay]["peers"] = json!([LOOP[1].key()]));
    reject(&|g| g["sites"][relay]["peers"] = json!([LOOP[2].key(), LOOP[2].key()]));
    reject(&|g| g["sites"][relay]["peers"] = json!([-1]));
    reject(&|g| g["nodes"][0] = json!({"Fork":[0,1]}));
    reject(&|g| g["nodes"][0] = json!({"Cell":[-1,0]}));
    raw["terrain"].as_object_mut().unwrap().remove("heat");
    assert!(read(&raw).is_ok());
    fs::remove_file(path).unwrap();
}

#[test]
fn high_heat_source_and_relays_resume_hot_and_cool_without_losing_a_contact() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let (live, native) = placed(version, &HOT);
        connect(&live, &HOT, &mut None);
        let step = |w: &DynamicWorld, tick| {
            w.game_state.simulation_time.advance(1.);
            for s in HOT {
                let enabled = match s.0 {
                    418 => !(263..=309).contains(&tick),
                    206..=208 => !(120..=159).contains(&tick),
                    _ => true,
                };
                w.tiles.get_mut(&s.key()).unwrap().enabled = enabled;
            }
            simulate_heat_network(w, 1., &HashMap::new());
            HOT.map(|s| heat::sense(&w.tiles.get(&s.key()).unwrap()))
        };
        let mut peak = [0.; 6];
        for tick in 1..=16 {
            peak = step(&live, tick);
        }
        assert_eq!(&peak[..4], &[1000.; 4]);
        let mut restored = restarted(&live, "hot line", &native);
        for tick in 17..=480 {
            assert_eq!(
                step(&restored, tick),
                step(&live, tick),
                "{} tick {tick}",
                version.name()
            );
            if matches!(tick, 120 | 160 | 287 | 361) {
                restored = restarted(&restored, "thermal transition", &native);
            }
        }
    }
}
