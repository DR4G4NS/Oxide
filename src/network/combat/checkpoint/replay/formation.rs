//! A command saves the shared destination. Each controller also needs
//! its resolved offset and the original ray for the next queued order.
use super::*;
use crate::network::codec::Writes;
use crate::{
    compat_target::SimulationVersion,
    engine::msav_roundtrip::load_msav_world_for,
    network::{
        decoders::{apply_player_commands, CommandUnitsRequest},
        simulation::{simulate_allied_units, simulate_unit_collisions},
        units::{collision::sample_motion, formation},
    },
};
use std::sync::Arc;

fn order(w: &DynamicWorld, ids: &[i32], queue: bool, done: bool) {
    let (pos_x, pos_y) = if queue { (72., 246.) } else { (228., 138.) };
    assert!(apply_player_commands(
        w,
        12,
        1,
        &CommandUnitsRequest {
            unit_ids: ids.to_vec(),
            build_target: -1,
            unit_target_type: 0,
            unit_target_id: 0,
            pos_x,
            pos_y,
            queue_command: queue,
            final_batch: done,
        }
    ));
}

fn squad(version: SimulationVersion) -> (Arc<DynamicWorld>, Vec<u8>, Vec<i32>) {
    let (mut base, _) = test_world();
    base.floors.fill(33);
    base.wave_rules.write().unit_cap = 100;
    let native = save_msav_world(&base).unwrap();
    let w = load_msav_world_for(&native, "march", version).unwrap();
    let ids: Vec<_> = [0, 15, 0, 15, 0, 15]
        .into_iter()
        .enumerate()
        .map(|(i, kind)| {
            spawn_unit_world(&w, kind, 1, 54. + 12. * i as f32, 80. + 5. * i as f32, 0.).unwrap()
        })
        .collect();
    order(&w, &ids[..2], false, false);
    order(&w, &ids[2..], false, true);
    order(&w, &ids, true, true);
    assert_eq!(w.game_state.extras.formation_slots.len(), ids.len());
    (w, native, ids)
}

#[test]
fn formed_squad_resumes_each_member_across_queued_waypoints() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let (live, native, ids) = squad(version);
        *live.game_state.simulation_time.write() = 1000.;
        for _ in 0..9 {
            step(&live);
        }
        let msav = save_msav_world(&live).unwrap();
        let cold = load_msav_world_for(&msav, "native march", version).unwrap();
        assert!(cold.game_state.extras.formation_slots.is_empty());
        assert_eq!(
            cold.unit_orders
                .iter()
                .filter(|o| o.queue.len() == 1)
                .count(),
            ids.len()
        );
        let mut other = restarted(&live, "queued formation", &native);
        let mut promoted = std::collections::HashSet::new();
        let mut data = Vec::new();
        for &id in &ids {
            data.write_i(id).unwrap();
        }
        for tick in 0..440 {
            for &id in &ids {
                let sample = |world: &DynamicWorld| {
                    let u = world.enemies.get(&id).unwrap().clone();
                    let o = world.unit_orders.get(&id).unwrap().clone();
                    let target = formation::destination(
                        world,
                        id,
                        (o.target_x.unwrap_or(0.), o.target_y.unwrap_or(0.)),
                    );
                    (
                        (u.x, u.y),
                        (u.velocity_x, u.velocity_y),
                        u.rotation,
                        target,
                        o.queue.len(),
                    )
                };
                let restored = sample(&other);
                let ((x, y), (vx, vy), heading, (tx, ty), queue) = restored;
                for value in [x, y, vx, vy, heading, tx, ty] {
                    data.write_f(value).unwrap();
                }
                data.write_b(queue as u8).unwrap();
                assert_eq!(
                    sample(&live),
                    restored,
                    "{} id {id} tick {tick}",
                    version.name()
                );
                if live.unit_orders.get(&id).unwrap().target_y == Some(246.) {
                    promoted.insert(id);
                }
            }
            step(&live);
            step(&other);
            if matches!(tick, 38 | 133 | 245 | 370) {
                other = restarted(&other, "formation in transit", &native);
            }
        }
        assert_eq!(promoted.len(), ids.len());
        if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("group-march-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
        assert!(other.game_state.extras.formation_slots.len() < ids.len());
    }
}

fn step(w: &DynamicWorld) {
    w.game_state.simulation_time.advance(1.);
    w.game_state
        .world_ticks
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    simulate_unit_collisions(w);
    sample_motion(w, 1.);
    simulate_allied_units(w, &NOOP, 1.);
}

#[test]
fn malformed_or_unissued_slots_are_rejected_and_unfinished_batches_expire() {
    use serde_json::{json, Value};
    let (w, native, ids) = squad(SimulationVersion::Current);
    let path = checkpoint(&w);
    let mut original: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let read = |data: &Value| {
        std::fs::write(&path, serde_json::to_vec(data).unwrap()).unwrap();
        load_tiles(&path, Some((w.width, w.height)))
    };
    assert!(read(&original).is_ok());
    let rows = &original["combat"]["formation"];
    assert_eq!(rows.as_array().unwrap().len(), 6);
    assert_eq!(rows[1][1]["airborne"], true);
    for case in 0..6 {
        let mut data = original.clone();
        let group = &mut data["combat"]["formation"];
        match case {
            0 => group[0][0] = json!(555),
            1 => group[1] = group[0].clone(),
            2 => group[0][1]["original"][0] = json!(1e30),
            3 => group[0][1]["offset"][1] = json!(-1e40),
            4 => group[1][1]["offset"][0] = json!(890.),
            _ => data["unit_orders"] = json!([]),
        }
        assert!(read(&data).is_err(), "formation case {case}");
    }
    original["combat"]
        .as_object_mut()
        .unwrap()
        .remove("formation");
    assert!(read(&original).is_ok());
    std::fs::remove_file(path).unwrap();

    order(&w, &ids[..2], false, false);
    assert_eq!(w.game_state.extras.command_batches.lock().len(), 1);
    let other = restarted(&w, "incomplete batch", &native);
    assert!(other.game_state.extras.command_batches.lock().is_empty());
    assert_eq!(other.game_state.extras.formation_slots.len(), 4);
    for id in &ids[..2] {
        assert!(!other.game_state.extras.formation_slots.contains_key(id));
    }
}
