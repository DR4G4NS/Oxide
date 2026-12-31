//! A blocked direction takes an update to become available. Compare
//! full startup against the running game at each side of that boundary.
use super::*;
use crate::{
    compat_target::SimulationVersion,
    engine::msav_roundtrip::load_msav_world_for,
    network::{units::unit_orders::flow, world::DynamicTile},
};
use std::sync::{atomic::Ordering, Arc};

fn barrier(version: SimulationVersion) -> (Arc<DynamicWorld>, Vec<u8>, i32) {
    let (mut base, _) = test_world();
    base.floors.fill(33);
    base.wave_rules.write().unit_cap = 100;
    let native = save_msav_world(&base).unwrap();
    let w = load_msav_world_for(&native, "detour", version).unwrap();
    for row in 8..=30 {
        let position = (19 << 16) | row;
        w.tiles.insert(
            position,
            DynamicTile {
                block: 216,
                position,
                team: 1,
                enabled: true,
                health: 320.,
                occupied: vec![position],
                config: vec![0],
                ..Default::default()
            },
        );
        w.tile_footprint.insert(position, position);
    }
    w.game_state.world_ticks.store(220, Ordering::Relaxed);
    *w.game_state.simulation_time.write() = 1000.;
    let id = spawn_unit_world(&w, 0, 1, 64., 152., 0.).unwrap();
    (w, native, id)
}

fn advance(w: &DynamicWorld, n: u64) {
    w.game_state.world_ticks.fetch_add(n, Ordering::Relaxed);
    for _ in 0..n {
        w.game_state.simulation_time.advance(1.);
    }
}

type Decision = (bool, bool, (f32, f32), Option<(i32, i32)>);
fn route(w: &DynamicWorld, id: i32, y: f32) -> Decision {
    let u = w.enemies.get(&id).unwrap().clone();
    let r = flow::request(w, &u, (248., y), (248., y));
    (r.should_move, r.unreachable, (r.dest_x, r.dest_y), r.next)
}

#[test]
fn restored_routes_keep_the_ready_step_retarget_cooldown_and_request_expiry() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        for idle in [0, 9, 10, 29, 30, 31] {
            let (w, native, id) = barrier(version);
            assert!(!route(&w, id, 64.).0);
            advance(&w, idle);
            let mut other = restarted(&w, "waiting for route", &native);
            assert_eq!(other.game_state.world_ticks.load(Ordering::Relaxed), 0);
            for (i, y) in [
                64., 64., 248., 248., 232., 232., 64., 64., 64., 248., 224., 224.,
            ]
            .into_iter()
            .enumerate()
            {
                for world in [w.as_ref(), &other] {
                    advance(world, 1);
                    if i == 4 {
                        world.enemies.get_mut(&id).unwrap().x = 72.;
                    }
                }
                let path = route(&w, id, y);
                if i == 0 {
                    assert_eq!(path.0, idle < 10);
                }
                assert_eq!(
                    path,
                    route(&other, id, y),
                    "{} idle={idle} step={i}",
                    version.name()
                );
                if matches!(i, 2 | 5 | 8) {
                    other = restarted(&other, "changed destination", &native);
                }
            }
        }
    }
}

#[test]
fn a_block_change_invalidates_shared_gradients_before_a_restart() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let (w, native, id) = barrier(version);
        for _ in 0..2 {
            advance(&w, 1);
            route(&w, id, 152.);
        }
        assert!(w.game_state.extras.path_requests.contains_key(&id));
        for y in 16..=22 {
            let position = (19 << 16) | y;
            w.tile_footprint.remove(&position);
            w.tiles.remove(&position);
        }
        w.navigation_revision.fetch_add(1, Ordering::Relaxed);
        let other = restarted(&w, "open channel", &native);
        let path = route(&w, id, 152.);
        assert_eq!(path.2, (248., 152.));
        assert_eq!(path, route(&other, id, 152.));
    }
}

#[test]
fn gradient_checkpoints_reject_bad_indices_ages_and_overlapping_regions() {
    use serde_json::{json, Value};
    let (w, _, id) = barrier(SimulationVersion::Previous);
    for _ in 0..2 {
        advance(&w, 1);
        route(&w, id, 64.);
    }
    let path = checkpoint(&w);
    let mut raw: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let read = |data: &Value| {
        std::fs::write(&path, serde_json::to_vec(data).unwrap()).unwrap();
        load_tiles(&path, Some((w.width, w.height)))
    };
    assert!(read(&raw).is_ok());
    let routes = &raw["combat"]["routes"];
    assert_eq!(routes["grids"][0]["paths"].as_array().unwrap().len(), 1);
    let first = &routes["grids"][0]["paths"][0];
    let opened = first["opened"][0].clone();
    for case in 0..19 {
        let mut data = raw.clone();
        let saved = &mut data["combat"]["routes"];
        let request = &mut saved["requests"][0];
        match case {
            0 => request["id"] = json!(655),
            1 => request["age"] = json!(11),
            2 => request["state"]["waypoint"] = json!(1600),
            3 => request["state"]["ray_cell"] = json!(1601),
            4 => request["state"]["origin"] = json!(1_000_000),
            5 => request["state"]["previous_field"] = json!(1_234_567),
            6 => request["state"]["began"] = json!(1e60),
            7 => saved["requests"]
                .as_array_mut()
                .unwrap()
                .push(routes["requests"][0].clone()),
            8 => saved["grids"]
                .as_array_mut()
                .unwrap()
                .push(routes["grids"][0].clone()),
            9 => saved["grids"][0]["paths"] = json!([first, first]),
            18 => saved["grids"][0]["paths"] = json!([]),
            _ => {
                let p = &mut saved["grids"][0]["paths"][0];
                match case {
                    10 => p["age"] = json!(31),
                    11 => p["target"] = json!(1600),
                    12 => p["opened"] = json!([]),
                    13 => p["opened"][1] = opened.clone(),
                    14 => p["opened"][0] = json!([-1, 0]),
                    15 => p["missing"] = json!([opened]),
                    16 => p["missing"] = json!([[0, 4]]),
                    _ => p["missing"] = json!([[0, 0], [0, 0]]),
                }
            }
        }
        assert!(read(&data).is_err(), "accepted route case {case}");
    }
    raw["combat"].as_object_mut().unwrap().remove("routes");
    assert!(read(&raw).is_ok());
    std::fs::remove_file(path).unwrap();
}
