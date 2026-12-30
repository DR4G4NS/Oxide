//! Compare a mid-air save, the initial world stream, normal sync
//! batches and a full restart on both sides of the same impact.
use super::super::super::{advance_destruction, kill_enemy, tests::test_world};
use crate::{
    engine::{
        msav_roundtrip::{load_msav_world, save_msav_world},
        save_io::network_world_entities,
    },
    network::{
        codec::Writes,
        outbound::NOOP,
        units::{carried_body, spawn_unit_world, unit_fields::stack_record},
        wire::{encode_enemy_entity_snapshots, persistence::tile_tests::restarted},
        world::{CarriedPayload, DynamicWorld, EnemyUnit},
    },
};
use std::{fs, path::PathBuf};

mod control;
mod effects;
mod loader;
mod orders;
mod targets;
mod work;

fn body(out: &mut Vec<u8>, u: &EnemyUnit) {
    out.write_i(u.id).unwrap();
    out.write_s(u.unit_type).unwrap();
    out.write_b(u.team).unwrap();
    out.write_bool(u.spawned_by_core).unwrap();
    for v in [
        u.x,
        u.y,
        u.velocity_x,
        u.velocity_y,
        u.rotation,
        u.health,
        u.elevation,
        u.shield,
    ] {
        out.write_f(v).unwrap();
    }
    let stack = stack_record(u);
    out.write_s(stack.0).unwrap();
    out.write_i(stack.1).unwrap();
    fn passengers(out: &mut Vec<u8>, u: &EnemyUnit) {
        out.write_b(u.payloads.len() as u8).unwrap();
        for cargo in &u.payloads {
            let CarriedPayload::Unit(child) = cargo else {
                panic!("unexpected building")
            };
            out.write_s(child.unit_type).unwrap();
            for value in [child.x, child.y, child.rotation] {
                out.write_f(value).unwrap();
            }
            passengers(out, child);
        }
    }
    passengers(out, u);
}

fn sample(w: &DynamicWorld, out: &mut Vec<u8>) {
    let units = w.synced_units();
    out.write_s(units.len() as i16).unwrap();
    out.write_i(w.game_state.game_stats.read().enemy_units_destroyed as i32)
        .unwrap();
    for u in units {
        body(out, &u);
    }
    sync(w, out);
}

fn sync(w: &DynamicWorld, out: &mut Vec<u8>) {
    let frames = encode_enemy_entity_snapshots(w).unwrap();
    out.write_s(frames.len() as i16).unwrap();
    for frame in frames {
        out.write_i(frame.len() as i32).unwrap();
        out.extend(frame);
    }
}

fn continue_fall(w: &DynamicWorld) -> Vec<u8> {
    let mut data = Vec::new();
    assert_eq!(w.enemies.len(), 2);
    assert_eq!(w.game_state.extras.destruction.lock().wrecks.len(), 4);
    for step in 0..=60 {
        if step > 0 {
            *w.game_state.simulation_time.write() = step as f32;
            advance_destruction(w, &NOOP, 1.);
        }
        sample(w, &mut data);
    }
    assert!(w.game_state.extras.destruction.lock().wrecks.is_empty());
    assert_eq!(w.synced_units().len(), 2);
    assert_eq!(w.game_state.game_stats.read().enemy_units_destroyed, 3);
    data
}

#[test]
fn falling_aircraft_restore_their_hold_and_group_slot_on_every_world_stream() {
    let root = std::env::var_os("OXIDE_FALL_FIXTURES").map(PathBuf::from);
    let (mut base, _) = test_world();
    base.floors.fill(33);
    {
        let mut r = base.wave_rules.write();
        r.unit_cap = 100;
        r.unit_cap_variable = false;
        r.unit_crash_damage_multiplier = 0.;
        r.damage_explosions = false;
        r.env = 1;
    }
    let mut doomed = vec![];
    for (index, kind) in [15, 0, 24, 19, 59, 1].into_iter().enumerate() {
        let team = if kind == 59 { 1 } else { 2 };
        let id = spawn_unit_world(&base, kind, team, 48. + 40. * index as f32, 160., 90.).unwrap();
        if matches!(kind, 0 | 1) {
            continue;
        }
        let mut u = base.enemies.get_mut(&id).unwrap();
        u.spawned_by_core = kind == 59;
        u.elevation = match kind {
            15 => 0.81,
            19 => 0.62,
            _ => 1.,
        };
        u.velocity_x = if index % 2 == 0 { 0.53125 } else { -0.1875 };
        u.velocity_y = -0.125;
        u.shield = if kind == 24 { 7000. } else { 0. };
        u.items = vec![(3, 7)];
        if kind == 24 {
            let mut mega = carried_body(&base, 22, team).unwrap();
            mega.payloads
                .push(CarriedPayload::Unit(carried_body(&base, 0, team).unwrap()));
            u.payloads.push(CarriedPayload::Unit(mega));
        }
        doomed.push(id);
    }
    let all = base.active_unit_ids();
    let source = save_msav_world(&base).unwrap();
    let w = load_msav_world(&source, "flight").unwrap();
    for id in doomed {
        w.enemies.get_mut(&id).unwrap().health = -11.5;
        kill_enemy(&w, &NOOP, id);
    }
    for _ in 0..11 {
        advance_destruction(&w, &NOOP, 1.);
    }
    assert_eq!(
        w.synced_units().iter().map(|u| u.id).collect::<Vec<_>>(),
        all
    );
    let native = save_msav_world(&w).unwrap();
    let stream = network_world_entities(&w, 2).unwrap();
    let json = restarted(&w, "in flight", &source);
    let checkpoint = save_msav_world(&json).unwrap();
    let via_native = load_msav_world(&native, "native-flight").unwrap();
    assert_eq!(*via_native.game_state.core_health.read(), 0.);
    let run = continue_fall(&w);
    let from_json = continue_fall(&json);
    if let Some(index) = from_json.iter().zip(&run).position(|(a, b)| a != b) {
        panic!(
            "checkpoint differs at byte {index}, restored {} live {}",
            from_json[index], run[index]
        );
    }
    assert_eq!(from_json.len(), run.len());
    let after_native = restarted(&via_native, "recovered flight", &native);
    let from_native = continue_fall(&via_native);
    assert!(continue_fall(&after_native) == from_native);
    assert_ne!(
        run.len(),
        from_native.len(),
        "the orphan leaves on the first native update"
    );
    if let Some(dir) = std::env::var_os("OXIDE_FALL_READBACK") {
        let raw = fs::read(PathBuf::from(dir).join("official.msav")).unwrap();
        let official = load_msav_world(&raw, "official").unwrap();
        let replay = continue_fall(&official);
        if let Some(index) = replay.iter().zip(&from_native).position(|(a, b)| a != b) {
            panic!(
                "JAR save differs at byte {index}: {} vs {}",
                replay[index], from_native[index]
            );
        }
        assert_eq!(replay.len(), from_native.len());
    }
    if let Some(dir) = root {
        for (name, bytes) in [
            ("before.msav", source),
            ("fall.msav", native),
            ("after-json.msav", checkpoint),
            ("entities.bin", stream),
            ("live.bin", run),
            ("native.bin", from_native),
        ] {
            fs::write(dir.join(name), bytes).unwrap();
        }
    }
}

#[test]
fn readers_keep_the_last_complete_flight_during_a_controller_step() {
    use crate::network::economy::team_unit_count;
    let (mut base, _) = test_world();
    base.floors.fill(33);
    base.wave_rules.write().unit_cap = 40;
    let id = spawn_unit_world(&base, 15, 1, 80., 96., 90.).unwrap();
    let other = spawn_unit_world(&base, 24, 2, 192., 96., 90.).unwrap();
    for key in [id, other] {
        base.enemies.get_mut(&key).unwrap().health = -1.;
    }
    let source = save_msav_world(&base).unwrap();
    let w = load_msav_world(&source, "during-flight").unwrap();
    let queue = &w.game_state.extras.destruction;
    let check = |world: &DynamicWorld, x: f32| {
        let bodies = world.synced_units();
        assert_eq!(bodies.iter().map(|u| u.id).collect::<Vec<_>>(), [id, other]);
        assert_eq!(bodies[0].x, x);
        assert_eq!(world.descending_controller(id).unwrap().x, x);
        assert_eq!(team_unit_count(world, 1, 15), 1);
    };
    check(&w, 80.);
    let mut moving = queue.lock().begin_descent(id).unwrap();
    moving.unit.x += 4.;
    moving.elevation -= 0.04;
    // Take the same paths as a concurrent network reader and save worker,
    // without depending on the operating system to interrupt at this point.
    check(&w, 80.);
    let json = restarted(&w, "during-flight", &source);
    check(&json, 80.);
    let msav = save_msav_world(&w).unwrap();
    check(&load_msav_world(&msav, "read-flight").unwrap(), 80.);
    queue.lock().finish_descent(Some(moving));
    check(&w, 84.);
    queue.lock().begin_descent(id).unwrap();
    queue.lock().finish_descent(None);
    assert!(w.descending_controller(id).is_none());
    assert_eq!(team_unit_count(&w, 1, 15), 0);
    assert_eq!(w.synced_units()[0].id, other);
}

#[test]
fn fall_records_require_one_matching_aircraft_and_an_exclusive_lifecycle() {
    use crate::network::wire::persistence::{load_tiles, tile_tests::checkpoint};
    use serde_json::{json, Value};
    let (w, _) = test_world();
    let id = spawn_unit_world(&w, 15, 2, 80., 80., 90.).unwrap();
    w.enemies.get_mut(&id).unwrap().health = -1.;
    kill_enemy(&w, &NOOP, id);
    let path = checkpoint(&w);
    let source: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let read = || load_tiles(&path, Some((w.width, w.height)));
    let loaded = read().unwrap();
    assert_eq!(loaded.falls.len(), 1);
    assert_eq!(loaded.enemies[0].id, id);
    for case in 0..12 {
        let mut changed = source.clone();
        match case {
            0 => changed["falls"][0]["id"] = json!(id + 1),
            1 => changed["falls"]
                .as_array_mut()
                .unwrap()
                .push(source["falls"][0].clone()),
            2 => changed["pending_cap_deaths"] = json!([id]),
            3 => changed["falls"][0]["drag"] = json!(-1.),
            4 => changed["falls"][0]["orphan"] = json!(true),
            5 => changed["enemies"][0]["unit_type"] = json!(0),
            6 => changed["enemies"][0]["health"] = json!(1.),
            7 => changed["enemies"] = json!([]),
            8 => changed["falls"][0]["healed"] = json!(true),
            9 | 10 => {
                changed["falls"][0]["healed"] = json!(true);
                changed["falls"][0]["controller_active"] = json!(case == 9);
                changed["enemies"][0]["health"] = json!(if case == 9 { 1. } else { 1_000_000. });
            }
            _ => changed["falls"][0]["drag"] = json!(1001.),
        }
        fs::write(&path, serde_json::to_vec(&changed).unwrap()).unwrap();
        let error = read()
            .err()
            .unwrap_or_else(|| panic!("accepted case {case}"));
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    }
    fs::remove_file(path).unwrap();
}
