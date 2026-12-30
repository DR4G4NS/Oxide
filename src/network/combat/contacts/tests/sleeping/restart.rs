//! Loading the same tiles in generation order would reawaken a sleeping
//! conveyor and lose the swap that moved a turret earlier in the group.
use super::*;
use crate::{
    compat_target::SimulationVersion,
    engine::msav_roundtrip::{load_msav_world_for, save_msav_world},
    network::{
        buildings::activity::simulate_active_buildings, wire::persistence::tile_tests::restarted,
    },
};
use std::sync::Arc;

type Sites = Vec<(i32, u64)>;

fn setup(version: SimulationVersion) -> (Arc<DynamicWorld>, Vec<u8>, Sites) {
    let (mut base, _) = test_world();
    base.floors.fill(33);
    let native = save_msav_world(&base).unwrap();
    let w = load_msav_world_for(&native, "transports", version).unwrap();
    let mut sites = Vec::new();
    for (i, kind) in [257, 286, 349, 258, 349].into_iter().enumerate() {
        let pos = location(i);
        insert_wall_at_team(&w, pos, kind, 1, crate::game::content::block_health(kind));
        let age = next_building_generation();
        w.tiles.get_mut(&pos).unwrap().generation = age;
        after_placement(&w, pos, &[0]);
        sites.push((pos, age));
    }
    (w, native, sites)
}

fn order(w: &DynamicWorld, sites: &Sites) -> Vec<Option<usize>> {
    let group = w.game_state.extras.buildings.lock();
    sites
        .iter()
        .map(|&(pos, age)| group.slot(pos, age))
        .collect()
}

fn tick(w: &DynamicWorld, sites: &Sites, step: usize) {
    w.game_state.simulation_time.advance(1.);
    if step == 82 {
        trigger(w, sites[0].0, 257, 1);
    }
    if step == 129 {
        trigger(w, sites[1].0, 286, 1);
    }
    simulate_active_buildings(w, &NOOP, 1., &HashMap::new());
}

#[test]
fn idle_clock_and_building_turns_survive_startup_sleep_and_reactivation() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let (live, native, sites) = setup(version);
        for t in 0..59 {
            tick(&live, &sites, t);
        }
        let mut other = restarted(&live, "last idle turn", &native);
        for step in 59..230 {
            tick(&live, &sites, step);
            tick(&other, &sites, step);
            let slots = order(&live, &sites);
            if step == 59 {
                assert!(slots[0].is_none());
                assert_eq!(slots[4], Some(0));
            }
            if step == 82 {
                assert_eq!(slots[0], Some(2));
            }
            assert_eq!(
                slots,
                order(&other, &sites),
                "{} tick {step}",
                version.name()
            );
            if matches!(step, 64 | 82 | 128 | 161) {
                other = restarted(&other, "another building pass", &native);
            }
        }
    }
}

#[test]
fn saved_turns_cannot_duplicate_omit_or_suspend_arbitrary_buildings() {
    use crate::network::wire::persistence::{load_tiles, tile_tests::checkpoint};
    use serde_json::{json, Value};
    use std::fs;
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let (w, _, sites) = setup(version);
        for step in 0..87 {
            tick(&w, &sites, step);
        }
        let path = checkpoint(&w);
        let mut raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let read = |data: &Value| {
            fs::write(&path, serde_json::to_vec(data).unwrap()).unwrap();
            load_tiles(&path, Some((w.width, w.height)))
        };
        assert!(read(&raw).is_ok());
        let turns = &raw["terrain"]["building_order"];
        let active = turns["active"].as_array().unwrap();
        let sleeping = turns["sleeping"].as_array().unwrap();
        let idle = &turns["idle"][0];
        assert_eq!((active.len(), sleeping.len()), (3, 2));
        assert_eq!(idle, &json!([sites[0].0, 5.]));
        let reject = |change: &dyn Fn(&mut Value)| {
            let mut bad = raw.clone();
            change(&mut bad["terrain"]["building_order"]);
            match read(&bad) {
                Ok(_) => panic!(
                    "accepted invalid building order {}",
                    bad["terrain"]["building_order"]
                ),
                Err(e) => assert_eq!(e.to_string(), "invalid building update order"),
            }
        };
        reject(&|g| g["active"][1] = active[0].clone());
        reject(&|g| g["sleeping"][0] = active[1].clone());
        reject(&|g| g["sleeping"][0] = sleeping[1].clone());
        reject(&|g| g["sleeping"] = json!([sleeping[0]]));
        reject(&|g| g["active"][1][1] = json!(u64::MAX));
        reject(&|g| g["sleeping"][1][1] = json!(u64::MAX));
        reject(&|g| g["active"][1][0] = json!(-1));
        reject(&|g| {
            g["active"][0] = sleeping[0].clone();
            g["sleeping"][0] = active[0].clone();
        });
        reject(&|g| g["idle"] = json!([idle, idle]));
        reject(&|g| g["idle"][0][0] = active[0][0].clone());
        reject(&|g| g["idle"][0][0] = sleeping[0][0].clone());
        reject(&|g| g["idle"][0][1] = json!(-0.25));
        reject(&|g| g["idle"][0][1] = json!(60.));
        raw["terrain"]
            .as_object_mut()
            .unwrap()
            .remove("building_order");
        assert!(read(&raw).is_ok());
        fs::remove_file(path).unwrap();
    }
}

#[test]
fn saving_reconciles_replacements_in_a_private_copy() {
    let (w, native, mut sites) = setup(SimulationVersion::Current);
    for step in 0..87 {
        tick(&w, &sites, step);
    }
    let before = order(&w, &sites);
    let old_sites = sites.clone();
    for i in [0, 1, 4] {
        let age = next_building_generation();
        w.tiles.get_mut(&sites[i].0).unwrap().generation = age;
        sites[i].1 = age;
    }
    let resumed = restarted(&w, "after replacement", &native);
    assert_eq!(order(&w, &old_sites), before);
    for step in 87..192 {
        tick(&w, &sites, step);
        tick(&resumed, &sites, step);
        assert_eq!(
            order(&w, &sites),
            order(&resumed, &sites),
            "replacement tick {step}"
        );
    }
}
