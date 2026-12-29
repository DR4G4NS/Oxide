use super::{load_msav_world, prepared, save_msav_world, DynamicWorld, GameMode};
use crate::{
    engine::save_io::write_unit_entity_body,
    logic::{LAccess, SensorValue, WorldView},
    network::{
        codec::Reads,
        outbound::NOOP,
        simulation::simulate_all_unit_statuses,
        units::{
            activity::{advance, Activity},
            enemy_spec,
            mining::active_mine_tile,
            new_body,
        },
        wire::{encode::write_unit_sync, persistence::tile_tests::restarted},
    },
};
use std::{
    fs,
    io::{Cursor, Read},
    path::PathBuf,
};

fn compare(input: &mut Cursor<&[u8]>, rust: &[u8], name: &str, kind: i16) -> usize {
    let mut java = vec![0u8; input.read_i().unwrap() as usize];
    input.read_exact(&mut java).unwrap();
    if rust == java {
        return 0;
    }
    let diff: Vec<_> = rust
        .iter()
        .zip(&java)
        .enumerate()
        .filter_map(|(i, (a, b))| (a != b).then_some((i, *a, *b)))
        .take(7)
        .collect();
    eprintln!(
        "kind {kind} {name} bytes {}/{} diff {diff:?}",
        rust.len(),
        java.len()
    );
    1
}

fn check(world: &DynamicWorld, data: &[u8]) {
    let mut input = Cursor::new(data);
    let ids = world.active_unit_ids();
    assert_eq!(ids.len(), 65);
    let mut errors = 0;
    for &id in &ids {
        assert_eq!(id, input.read_i().unwrap());
        let body = world.enemies.get(&id).unwrap().clone();
        let native = write_unit_entity_body(&body, body.entity_class, Some(world)).unwrap();
        let mut sync = Vec::new();
        let mine = active_mine_tile(world, &body, None);
        write_unit_sync(&mut sync, Some(world), &body, 0., 0., mine, None).unwrap();
        errors += compare(&mut input, &native, "native", body.unit_type);
        errors += compare(&mut input, &sync, "sync", body.unit_type);
    }
    assert_eq!(errors, 0, "different initial records");
    let view = WorldView {
        world,
        processor_pos: 0,
        out: &NOOP,
    };
    for id in ids {
        let unit = world.enemies.get(&id).unwrap().clone();
        advance(world, &unit, 1.);
        let body = world.enemies.get(&id).unwrap().clone();
        let firing = input.read_bool().unwrap();
        let mine = input.read_i().unwrap();
        let timer = input.read_f().unwrap();
        let mining = input.read_bool().unwrap();
        let kind = unit.unit_type;
        assert_eq!(
            view.unit_sensor(id, LAccess::Shooting),
            SensorValue::Num(firing.into()),
            "trigger of {kind}"
        );
        assert_eq!(
            active_mine_tile(world, &body, None).unwrap_or(-1),
            mine,
            "mine of {kind}"
        );
        assert_eq!(body.mine_progress, timer, "progress of {kind}");
        assert_eq!(
            view.unit_sensor(id, LAccess::Mining),
            SensorValue::Num(mining.into()),
            "beam of {kind}"
        );
    }
    assert_eq!(input.position() as usize, data.len());
}

#[test]
fn saved_triggers_and_mining_survive_until_the_first_controller_update() {
    let w = prepared(GameMode::Sandbox);
    let mut body = new_body(&w, enemy_spec(0).unwrap(), 1, (480., 480.), 55., false);
    let id = body.id;
    let tile = (95 << 16) | 60;
    body.restored_activity = Activity::cold(true, Some(tile));
    w.register_unit_group(id);
    w.enemies.insert(id, body);
    let source = save_msav_world(&w).unwrap();
    let cold = load_msav_world(&source, "saved aim").unwrap();
    let restored = restarted(&cold, "saved aim", &source);
    let reloaded = restored.enemies.get(&id).unwrap().clone();
    assert_eq!(active_mine_tile(&restored, &reloaded, None), Some(tile));
    assert!(crate::network::combat::aim::firing(
        &restored, &reloaded, None
    ));
    restored.wave_rules.write().editor = true;
    simulate_all_unit_statuses(&restored, &NOOP, 1.);
    let held = restored.enemies.get(&id).unwrap().clone();
    assert_eq!(active_mine_tile(&restored, &held, None), Some(tile));
    assert!(crate::network::combat::aim::firing(&restored, &held, None));
    restored.wave_rules.write().editor = false;
    simulate_all_unit_statuses(&restored, &NOOP, 1.);
    assert!(restored
        .enemies
        .get(&id)
        .unwrap()
        .restored_activity
        .is_none());
    if let Some(dir) = std::env::var_os("OXIDE_MOTION_READBACK") {
        let dir = PathBuf::from(dir);
        for offset in [0, 35] {
            let file = dir.join(format!("activity-{offset}"));
            let data = fs::read(file.with_extension("bin")).unwrap();
            let native = fs::read(file.with_extension("msav")).unwrap();
            let cold = load_msav_world(&native, "activity").unwrap();
            let json = restarted(&cold, "activity", &native);
            check(&cold, &data);
            check(&json, &data);
        }
    }
}

#[test]
fn a_saved_beam_delivers_ore_until_a_new_command_takes_over() {
    use crate::network::{
        decoders::apply_set_unit_command,
        units::{mining::advance_mining_transfers, unit_fields::unit_stack},
    };
    let mut w = prepared(GameMode::Sandbox);
    let mut body = new_body(&w, enemy_spec(20).unwrap(), 1, (480., 480.), 0., false);
    let tile = 60 << 16 | 60;
    let index = (60 * w.width + 60) as usize;
    w.base_blocks[index] = 0;
    w.overlays[index] = 168;
    let id = body.id;
    body.restored_activity = Activity::cold(false, Some(tile));
    w.register_unit_group(id);
    w.enemies.insert(id, body);
    let source = save_msav_world(&w).unwrap();
    let live = load_msav_world(&source, "mono beam").unwrap();
    let run = |ticks| {
        for _ in 0..ticks {
            advance_mining_transfers(&live, 1.);
            simulate_all_unit_statuses(&live, &NOOP, 1.);
        }
    };
    run(40);
    let mono = live.enemies.get(&id).unwrap().clone();
    assert_eq!(active_mine_tile(&live, &mono, None), Some(tile));
    assert_eq!(unit_stack(&mono), Some((1, 1)));
    assert!(apply_set_unit_command(&live, &[id], 0));
    run(120);
    let mono = live.enemies.get(&id).unwrap().clone();
    assert_eq!(active_mine_tile(&live, &mono, None), None);
    assert_eq!(unit_stack(&mono), Some((1, 1)));
}

#[test]
fn held_weapons_resume_from_json_while_msav_rebuilds_inactive_mounts() {
    use crate::{
        network::{
            combat::aim, economy::payload, units::controller::write_unit_payload,
            world::CarriedPayload,
        },
        state::weapons::{Armament, Command},
    };
    let mut w = prepared(GameMode::Sandbox);
    let pos = (60 << 16) | 60;
    let index = (60 * w.width + 60) as usize;
    w.base_blocks[index] = 0;
    w.floors[index] = 33;
    w.overlays[index] = 168;
    let oct = new_body(&w, enemy_spec(24).unwrap(), 1, (480., 480.), 19., true);
    let id = oct.id;
    let pulsar = new_body(&w, enemy_spec(6).unwrap(), 1, (480., 480.), 73., true);
    let target = pulsar.id;
    for body in [oct, pulsar] {
        w.register_unit_group(body.id);
        w.enemies.insert(body.id, body);
    }
    let mut arms = Armament::new(6);
    let request = Command {
        aim: (571., 515.),
        shoot: true,
        rotate: true,
    };
    for mount in &mut arms.mounts {
        mount.reload = 11.5;
        mount.command = request;
    }
    w.weapon_aims.insert((false, target), (572., 515.));
    w.game_state.extras.weapons.insert(target, arms);
    w.game_state
        .extras
        .builders
        .entry(target)
        .or_default()
        .prebuild
        .beam = Some(pos);
    payload::pickup_nearest(&w, id, 1.2).expect("eligible Pulsar");
    let nested = |world: &DynamicWorld| {
        let carrier = world.enemies.get(&id).unwrap().clone();
        let CarriedPayload::Unit(passenger) = &carrier.payloads[0] else {
            panic!()
        };
        assert!(passenger.restored_activity.as_ref().unwrap().shooting);
        assert_eq!(
            passenger.restored_activity.as_ref().unwrap().mine,
            Some(pos)
        );
        let mut buf = Vec::new();
        write_unit_payload(&mut buf, passenger).unwrap();
        buf
    };
    let original = nested(&w);
    let native = save_msav_world(&w).unwrap();
    let live = restarted(&w, "held", &native);
    assert_eq!(nested(&live), original);
    let read = load_msav_world(&native, "passenger").unwrap();
    assert_ne!(nested(&read), original);
    for (world, loaded) in [(&live, true), (read.as_ref(), false)] {
        let carrier = world.enemies.get(&id).unwrap().clone();
        let drop = payload::drop_last(world, &carrier).unwrap();
        assert!(drop.dropped);
        let released = world
            .active_unit_ids()
            .into_iter()
            .find(|&p| p != id)
            .unwrap();
        let body = world.enemies.get(&released).unwrap().clone();
        assert_eq!(active_mine_tile(world, &body, None), Some(pos));
        assert!(aim::firing(world, &body, None));
        assert_eq!(
            aim::focus(world, released, None),
            if loaded { (572., 515.) } else { (0., 0.) }
        );
        let mounts = world.game_state.extras.weapons.get(&released);
        if loaded {
            let first = mounts.unwrap().mounts[0];
            assert!(first.command.shoot);
            assert_eq!(first.command.aim, request.aim);
            assert_eq!(first.reload, 11.5);
        } else {
            assert!(mounts.is_none());
        }
    }
}
