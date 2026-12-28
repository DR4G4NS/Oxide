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
    let run = continue_fall(&w);
    let from_json = continue_fall(&json);
    if let Some(index) = from_json.iter().zip(&run).position(|(a, b)| a != b) {
        panic!(
            "checkpoint differs at byte {index}, restored {} live {}",
            from_json[index], run[index]
        );
    }
    assert_eq!(from_json.len(), run.len());
    let from_native = continue_fall(&via_native);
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
