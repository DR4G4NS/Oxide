//! Contacts wait one physics frame before translating a body. The
//! checkpoint can fall between that sample, a death and its application.
use super::*;
use crate::{
    compat_target::SimulationVersion,
    engine::msav_roundtrip::load_msav_world_for,
    network::{
        combat::{advance_destruction, kill_enemy},
        simulation::simulate_unit_collisions,
        units::collision::{displacement, sample_motion},
    },
};
use std::sync::Arc;

fn pile(version: SimulationVersion) -> (Arc<DynamicWorld>, Vec<u8>, [i32; 4]) {
    let (mut base, _) = test_world();
    base.floors.fill(33);
    base.wave_rules.write().unit_cap = 100;
    let native = save_msav_world(&base).unwrap();
    let w = load_msav_world_for(&native, "contact restart", version).unwrap();
    for (index, layer) in w
        .game_state
        .extras
        .physics
        .lock()
        .layers
        .iter_mut()
        .enumerate()
    {
        layer.rng.set_seed(7100 + index as i64);
    }
    let ids = [
        (23, 122., 157.),
        (23, 134., 149.),
        (0, 92., 82.),
        (0, 92., 82.),
    ]
    .map(|(kind, x, y)| spawn_unit_world(&w, kind, 1, x, y, 0.).unwrap());
    assert!(!simulate_unit_collisions(&w));
    sample_motion(&w, 1.);
    assert_eq!(w.game_state.extras.physics.lock().pending.len(), 4);
    kill_enemy(&w, &NOOP, ids[1]);
    (w, native, ids)
}

#[test]
fn contacts_cross_json_restarts_while_native_saves_start_a_new_physics_frame() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let (live, native, ids) = pile(version);
        let bytes = save_msav_world(&live).unwrap();
        let fresh = load_msav_world_for(&bytes, "native contacts", version).unwrap();
        assert!(!simulate_unit_collisions(&fresh));
        assert!(fresh
            .synced_units()
            .iter()
            .any(|u| u.unit_type == 23 && u.x == 122.));
        let mut other = restarted(&live, "pending contacts", &native);
        for tick in 0..20 {
            for w in [live.as_ref(), &other] {
                if tick == 4 {
                    // Consume the next draw in the ground layer again.
                    for &id in &ids[2..] {
                        let mut u = w.enemies.get_mut(&id).unwrap();
                        (u.x, u.y) = (125., 105.);
                    }
                }
                simulate_unit_collisions(w);
                sample_motion(w, 1.);
                advance_destruction(w, &NOOP, 1.);
            }
            let positions = |w: &DynamicWorld| {
                w.synced_units()
                    .into_iter()
                    .map(|u| (u.id, u.x, u.y, u.elevation, displacement(w, u.id)))
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                positions(&live),
                positions(&other),
                "{} step={tick}",
                version.name()
            );
            if matches!(tick, 2 | 4 | 11) {
                other = restarted(&other, "another contact", &native);
            }
        }
    }
}

#[test]
fn contact_checkpoint_rejects_stale_bodies_and_forged_layers_but_reads_legacy_json() {
    use serde_json::{json, Value};
    let (world, _, _) = pile(SimulationVersion::Current);
    let path = checkpoint(&world);
    let mut original: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let read = |data: &Value| {
        std::fs::write(&path, serde_json::to_vec(data).unwrap()).unwrap();
        load_tiles(&path, Some((world.width, world.height)))
    };
    assert!(read(&original).is_ok());
    for case in 0..14 {
        let mut changed = original.clone();
        let contacts = &mut changed["combat"]["contacts"];
        let frame = &mut contacts["frame"];
        match case {
            0 => frame["members"][1] = frame["members"][0].clone(),
            1 => frame["members"][0][0] = json!(666),
            2 => frame["members"][0][1] = json!(4),
            3 => frame["layers"][0][1] = frame["layers"][0][0].clone(),
            4 => frame["layers"][2] = json!([]),
            5 => frame["layers"][3] = frame["layers"][2].take(),
            6 => frame["random"][3] = json!([0, 0]),
            7 => frame["pending"][0][0] = json!(666),
            8 => frame["pending"][1] = frame["pending"][0].clone(),
            9 => frame["pending"][0][1] = json!(1e30),
            10 => contacts["motion"][1] = contacts["motion"][0].clone(),
            11 => contacts["motion"][0][0] = json!(667),
            12 => contacts["motion"][0][1]["splash_distance"] = json!(-1),
            _ => contacts["motion"][0][1]["delta"][1] = json!(1e100),
        }
        assert!(read(&changed).is_err(), "accepted contact case {case}");
    }
    assert!(original["combat"]
        .as_object_mut()
        .unwrap()
        .remove("contacts")
        .is_some());
    assert!(read(&original).is_ok());
    std::fs::remove_file(path).unwrap();
}

#[test]
fn checkpoint_retires_stale_offsets_without_editing_the_current_frame() {
    let (world, native, ids) = pile(SimulationVersion::Current);
    world.enemies.remove(&ids[2]);
    world.unregister_unit_group(ids[2]);
    let arriving = spawn_unit_world(&world, 0, 1, 96., 83., 0.).unwrap();
    let other = restarted(&world, "retired contact", &native);
    assert_eq!(world.game_state.extras.physics.lock().pending.len(), 4);
    assert_eq!(other.game_state.extras.physics.lock().pending.len(), 3);
    assert!(!other
        .game_state
        .extras
        .unit_motion
        .lock()
        .contains_key(&ids[2]));
    for _ in 0..5 {
        for w in [world.as_ref(), &other] {
            simulate_unit_collisions(w);
            sample_motion(w, 1.);
        }
        let position = |w: &DynamicWorld| {
            let u = w.enemies.get(&arriving).unwrap();
            (u.x, u.y)
        };
        assert_eq!(position(&world), position(&other));
        assert_eq!(snapshot(&world), snapshot(&other));
    }
}

#[test]
fn an_empty_interval_between_waves_preserves_the_next_tie_break() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let (mut base, _) = test_world();
        base.floors.fill(33);
        base.wave_rules.write().unit_cap = 100;
        let native = save_msav_world(&base).unwrap();
        let live = load_msav_world_for(&native, "between waves", version).unwrap();
        let stack = |w: &DynamicWorld| {
            let ids = [0, 0].map(|kind| spawn_unit_world(w, kind, 1, 90., 80., 0.).unwrap());
            assert!(!simulate_unit_collisions(w));
            assert!(simulate_unit_collisions(w));
            ids.map(|id| {
                let u = w.enemies.get(&id).unwrap();
                (u.x, u.y)
            })
        };
        live.game_state.extras.physics.lock().layers[0]
            .rng
            .set_seed(882);
        stack(&live);
        for body in live.synced_units() {
            live.enemies.remove(&body.id);
            live.unregister_unit_group(body.id);
        }
        assert!(!simulate_unit_collisions(&live));
        assert!(live.synced_units().is_empty());
        let other = restarted(&live, "subsequent stack", &native);
        assert_eq!(stack(&live), stack(&other));
    }
}
