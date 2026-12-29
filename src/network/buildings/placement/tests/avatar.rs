use super::*;
use crate::logic::{LAccess, LObject, SensorValue, WorldView};
use crate::network::{
    combat::{advance_destruction, avatar, damage_player, simulate_player_combat},
    economy::payload::{payload_carrier, set_cargo},
    outbound::NOOP,
    wire::{
        encode::encode_initial_entity_snapshot_in,
        persistence::{load_tiles, persist_world_sync, snapshot_persisted_world},
        unit_control::apply_unit_control,
    },
    world::{register_team_core, TeamCore},
};

fn pilot(core: i16) -> (DynamicWorld, SessionPlayer) {
    let world = test_world();
    let mut player = player_for(0);
    player.controlled_unit = ControlledUnit::Core;
    player.x = 80.;
    player.y = 80.;
    player.rotation = 135.;
    player.carried_item = 0;
    player.carried_amount = 7;
    register_team_core(
        &world,
        1,
        TeamCore {
            position: pos(30, 30),
            block: core,
            health: 6000.,
            max_health: 6000.,
        },
    );
    let state = PlayerCombatState {
        core_kind: None,
        flag: 0.,
        uuid: player.uuid.clone(),
        unit_id: player.unit_id,
        player_id: player.id,
        x: 80.,
        y: 80.,
        health: avatar::spawn_health(&world, 1, 80., 80.),
        shield: 0.,
        team: 1,
        dead: false,
        respawn_timer: 0.,
        status_effect: -1,
        status_duration: 0.,
        statuses: vec![],
        payloads: vec![],
    };
    world.player_sessions.insert(player.unit_id, player.clone());
    world
        .player_profiles
        .insert(player.uuid.clone(), state.clone());
    world.players.insert(player.unit_id, state);
    (world, player)
}

fn capture(world: &DynamicWorld, player: &SessionPlayer, n: usize, records: &mut Vec<u8>) {
    let id = player.unit_id;
    let state = world.players.get(&id).unwrap().clone();
    let kind = payload_carrier(world, player).unwrap().unit_type;
    let hit = avatar::hittable_size(kind, !state.payloads.is_empty());
    assert_eq!(hit.is_some(), n > 0);
    assert_eq!(state.payloads.len(), n);
    assert_eq!(
        world
            .player_profiles
            .get(&player.uuid)
            .unwrap()
            .payloads
            .len(),
        n
    );
    let view = WorldView {
        world,
        processor_pos: pos(5, 5),
        out: &NOOP,
    };
    assert_eq!(
        view.unit_sensor(id, LAccess::PayloadCount),
        SensorValue::Num(n as f64)
    );
    assert_eq!(
        view.content_sensor(&LObject::Unit(id), &LObject::Block(216)),
        SensorValue::Num(n as f64)
    );
    assert_eq!(
        view.unit_sensor(id, LAccess::TotalItems),
        SensorValue::Num(7.)
    );
    let body = encode_initial_entity_snapshot_in(player, Some(&state), Some(world)).unwrap();
    records.extend(kind.to_be_bytes());
    records.extend((n as i32).to_be_bytes());
    records.extend(hit.unwrap_or(0.).to_be_bytes());
    records.extend(body);
    records.extend(0xdecaf004u32.to_be_bytes());
}

#[test]
fn erekir_core_hold_survives_pickup_drop_and_synchronized_player_bodies() {
    let mut bytes = vec![];
    for core in 342..=344 {
        let (world, player) = pilot(core);
        let id = player.unit_id;
        world
            .enemies
            .insert(10, dagger(10, 80., 80., 0., UnitAuthority::Command));
        assert!(apply_request_unit_payload(&world, &player, 10).is_empty());
        set_cargo(&world, id, &LObject::UnitType(0));
        capture(&world, &player, 0, &mut bytes);
        for i in 1..=4 {
            let site = insert_building(&world, 10 + i, 10, 216, 1);
            assert_eq!(apply_request_build_payload(&world, &player, site).len(), 1);
            assert!(!world.tiles.contains_key(&site));
            capture(&world, &player, i as usize, &mut bytes);
        }
        let site = insert_building(&world, 12, 10, 216, 1);
        assert!(apply_request_build_payload(&world, &player, site).is_empty());
        set_cargo(&world, id, &LObject::Block(216));
        assert!(world.tiles.contains_key(&site));
        world.enemies.remove(&10);
        for i in (0..4).rev() {
            let drop_y = 80. + (i as f32 + 1.) * 8.;
            assert_eq!(
                apply_request_drop_payload(&world, &player, 80., drop_y).len(),
                1
            );
            assert_eq!(world.tiles.get(&pos(10, 11 + i)).unwrap().block, 216);
            capture(&world, &player, i as usize, &mut bytes);
        }
        set_cargo(&world, id, &LObject::Block(217));
        assert_eq!(payload_carrier(&world, &player).unwrap().payloads.len(), 1);
        set_cargo(&world, id, &LObject::Null);
        assert!(payload_carrier(&world, &player)
            .unwrap()
            .payloads
            .is_empty());
    }
    if let Some(dir) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
        std::fs::write(
            std::path::PathBuf::from(dir).join("avatar-holds.bin"),
            bytes,
        )
        .unwrap();
    }
}

#[test]
fn leaving_a_core_ship_releases_its_hold_and_ownership() {
    for core in 339..=344 {
        let (world, mut pilot) = pilot(core);
        let id = pilot.unit_id;
        let site = insert_building(&world, 10, 12, 216, 1);
        let mut wrong = pilot.clone();
        wrong.id += 1;
        assert!(apply_request_build_payload(&world, &wrong, site).is_empty());
        assert_eq!(
            apply_request_build_payload(&world, &pilot, site).len(),
            usize::from(core >= 342)
        );
        let stale = pilot.clone();
        world
            .enemies
            .insert(10, dagger(10, 80., 80., 0., UnitAuthority::Command));
        assert_eq!(
            apply_unit_control(&world, &mut pilot, 2, 10),
            Some(ControlledUnit::Core)
        );
        assert!(world.players.get(&id).unwrap().payloads.is_empty());
        assert!(world
            .player_profiles
            .get(&pilot.uuid)
            .unwrap()
            .payloads
            .is_empty());
        assert!(payload_carrier(&world, &stale).is_none());
        assert!(apply_request_drop_payload(&world, &stale, 80., 88.).is_empty());
    }
}

#[test]
fn returning_to_the_core_discards_the_old_hold() {
    let (world, mut actor) = pilot(342);
    let old = actor.unit_id;
    set_cargo(&world, old, &LObject::Block(217));
    assert_eq!(world.players.get(&old).unwrap().payloads.len(), 1);
    assert_eq!(
        crate::network::wire::transfer::respawn_session_player(&mut actor, &world),
        Some(old)
    );
    assert!(!world.players.contains_key(&old));
    assert!(world
        .players
        .get(&actor.unit_id)
        .unwrap()
        .payloads
        .is_empty());
    assert!(world
        .player_profiles
        .get(&actor.uuid)
        .unwrap()
        .payloads
        .is_empty());
}

#[test]
fn falling_core_ships_keep_the_cargo_until_impact_and_respawn_empty() {
    for core in 342..=344 {
        let (world, pilot) = pilot(core);
        let id = pilot.unit_id;
        set_cargo(&world, id, &LObject::Block(217));
        assert!(damage_player(&world, &NOOP, id, 2000., -1, 0.));
        assert!(world.players.get(&id).unwrap().payloads.is_empty());
        assert!(world
            .player_profiles
            .get(&pilot.uuid)
            .unwrap()
            .payloads
            .is_empty());
        {
            let q = world.game_state.extras.destruction.lock();
            assert_eq!(q.wrecks.len(), 1);
            let wreck = &q.wrecks[0];
            assert!(wreck.hittable && wreck.unit.spawned_by_core);
            assert_eq!(wreck.unit.payloads.len(), 1);
            let impact = wreck.remains();
            assert!(impact.stack.is_none());
            assert_eq!(impact.cargo.len(), 1);
        }
        for _ in 0..180 {
            advance_destruction(&world, &NOOP, 1.);
            simulate_player_combat(&world, &NOOP, 1.);
        }
        assert!(world.game_state.extras.destruction.lock().wrecks.is_empty());
        let state = world.player_profiles.get(&pilot.uuid).unwrap();
        assert!(!state.dead);
        assert_ne!(state.unit_id, id);
        assert!(state.payloads.is_empty());
    }
}

#[test]
fn avatar_checkpoint_rejects_oversize_or_enemy_cargo_and_preserves_dynamic_status() {
    use crate::game::status::{ActiveStatus, DynamicStatus, STATUS_DYNAMIC};
    let (w, p) = pilot(342);
    set_cargo(&w, p.unit_id, &LObject::Block(217));
    let mut saved = snapshot_persisted_world(
        &w.tiles,
        &w.game_state,
        &w.enemies,
        &w.base_buildings,
        &w.player_profiles,
        &w.building_commands,
        &w.unit_orders,
        &w.team_build_plans.read(),
        &w.cores,
        &w.logic_flags,
        &w.puddles,
        String::new(),
    );
    let state = &mut saved.players[0];
    state.status_effect = STATUS_DYNAMIC;
    state.status_duration = f32::MAX;
    state.statuses.push(ActiveStatus {
        effect: STATUS_DYNAMIC,
        time: f32::MAX,
        damage_time: 0.,
        dynamic: Some(DynamicStatus {
            speed: 2.,
            ..Default::default()
        }),
    });
    let path = std::env::temp_dir().join(format!("oxide-core-hold-{}.json", std::process::id()));
    for case in 0..5 {
        let mut altered = saved.clone();
        let profile = &mut altered.players[0];
        match case {
            1 => profile.payloads.push(profile.payloads[0].clone()),
            2 => profile.team = 2,
            3 => profile.dead = true,
            4 => profile.statuses.clear(),
            _ => {}
        }
        persist_world_sync(&path, &altered).unwrap();
        let restored = load_tiles(&path, Some((80, 80))).unwrap();
        if case == 4 {
            assert!(restored.players.is_empty());
            continue;
        }
        assert_eq!(restored.players.len(), 1);
        let loaded = &restored.players[0];
        assert_eq!(loaded.payloads.len(), usize::from(case == 0));
        assert_eq!(loaded.statuses[0].time, f32::MAX);
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn privileged_writes_keep_the_pilot_and_each_controlled_body_in_sync() {
    use crate::{
        game::unit_types::{unit_player_controllable, unit_stats},
        logic::{LVar, SetPropKey},
        network::{codec::Writes, units::unit_fields::write_statuses},
    };
    let mut records = Vec::new();
    let mut count = 0;
    let kinds = (339..=344).map(|b| (b, None)).chain(
        (0..70)
            .filter(|&k| unit_player_controllable(k))
            .map(|k| (339, Some(k))),
    );
    for (block, kind) in kinds {
        let (world, mut actor) = pilot(block);
        let id = if let Some(kind) = kind {
            let stats = unit_stats(kind).unwrap();
            world.enemies.insert(
                10,
                EnemyUnit {
                    id: 10,
                    unit_type: kind,
                    entity_class: stats.entity_class,
                    team: 1,
                    health: stats.health,
                    x: 80.,
                    y: 80.,
                    move_speed: stats.speed,
                    status_effect: -1,
                    authority: UnitAuthority::Command,
                    ..Default::default()
                },
            );
            assert_eq!(
                apply_unit_control(&world, &mut actor, 2, 10),
                Some(ControlledUnit::Core)
            );
            10
        } else {
            actor.unit_id
        };
        let kind = payload_carrier(&world, &actor).unwrap().unit_type;
        records.write_s(kind).unwrap();
        records.write_bool(id == actor.unit_id).unwrap();
        let view = WorldView {
            world: &world,
            processor_pos: pos(4, 5),
            out: &NOOP,
        };
        let obj = LVar::new_obj("", LObject::Unit(id));
        let set = |access, value| {
            view.set_prop(&SetPropKey::Access(access), &obj, &LVar::new_num("", value))
        };
        for team in [
            LVar::new_num("", 260.),
            LVar::new_obj("", LObject::Team(3)),
            LVar::new_num("", -1.),
            LVar::new_obj("", LObject::Item(0)),
        ] {
            view.set_prop(&SetPropKey::Access(LAccess::Team), &obj, &team);
            let body = payload_carrier(&world, &actor).unwrap();
            let pilot = world.players.get(&actor.unit_id).unwrap().clone();
            assert_eq!(pilot.team, body.team);
            assert_eq!(
                world.player_profiles.get(&actor.uuid).unwrap().team,
                pilot.team
            );
            assert_eq!(body.unit_type, kind);
            records.write_b(body.team).unwrap();
            records.write_b(pilot.team).unwrap();
        }
        for (access, value) in [
            (LAccess::Health, 175.25),
            (LAccess::Shield, 50.),
            (LAccess::X, 13.25),
            (LAccess::Y, 16.5),
            (LAccess::VelocityX, -1.25),
            (LAccess::VelocityY, 2.75),
            (LAccess::Rotation, 254.),
            (LAccess::Flag, -1234.875),
            (LAccess::Speed, 28.5),
            (LAccess::Armor, 3.75),
        ] {
            set(access, value);
        }
        for (item, quantity) in [(0, 0.), (1, -1.), (16, 0.)] {
            view.set_prop(&SetPropKey::Item(item), &obj, &LVar::new_num("", quantity));
            let active = world.player_sessions.get(&actor.unit_id).unwrap().clone();
            assert_eq!((active.carried_item, active.carried_amount), (item, 0));
            let body = payload_carrier(&world, &actor).unwrap();
            crate::network::units::unit_fields::record_item_sensors(&mut records, &world, &body);
            if id == actor.unit_id {
                let state = world.players.get(&id).unwrap().clone();
                records.extend(
                    encode_initial_entity_snapshot_in(&active, Some(&state), Some(&world)).unwrap(),
                );
            }
        }
        view.set_prop(&SetPropKey::Item(1), &obj, &LVar::new_num("", 33.5));
        let body = payload_carrier(&world, &actor).unwrap();
        let active = world.player_sessions.get(&actor.unit_id).unwrap().clone();
        assert_eq!(
            (active.x, active.y, active.rotation),
            (body.x, body.y, body.rotation)
        );
        assert_eq!(
            (active.velocity_x, active.velocity_y),
            (body.velocity_x, body.velocity_y)
        );
        assert_eq!(active.carried_amount, body.items.first().map_or(0, |p| p.1));
        assert_eq!(
            view.unit_sensor(id, LAccess::Type),
            SensorValue::Obj(LObject::UnitType(kind))
        );
        assert_eq!(
            view.unit_sensor(id, LAccess::Controlled),
            SensorValue::Num(if body.entity_class == 2 { 0. } else { 2. })
        );
        assert_eq!(
            view.unit_sensor(id, LAccess::Flag),
            SensorValue::Num(-1234.875)
        );
        for v in [
            body.health,
            body.shield,
            body.x,
            body.y,
            body.velocity_x,
            body.velocity_y,
            body.rotation,
        ] {
            records.write_f(v).unwrap();
        }
        records.write_d(body.flag).unwrap();
        records.write_i(active.carried_amount).unwrap();
        records.write_s(active.carried_item).unwrap();
        let mut status = vec![];
        write_statuses(
            &mut status,
            &body.statuses,
            body.status_effect,
            body.status_duration,
        )
        .unwrap();
        records.write_i(status.len() as i32).unwrap();
        records.extend(status);
        for seconds in [2.5, 1.25, 0.] {
            view.set_prop(&SetPropKey::Status(1), &obj, &LVar::new_num("", seconds));
            let SensorValue::Num(s) = view.content_sensor(&obj.objval, &LObject::Status(1)) else {
                panic!()
            };
            records.write_f(s as f32).unwrap();
        }
        if id == actor.unit_id {
            let state = world.players.get(&id).unwrap().clone();
            let packet =
                encode_initial_entity_snapshot_in(&active, Some(&state), Some(&world)).unwrap();
            records.extend(packet);
            set(LAccess::Health, 0.);
            assert!(world.players.get(&id).unwrap().dead);
            assert!(world.player_profiles.get(&actor.uuid).unwrap().dead);
        } else {
            let state = world.players.get(&actor.unit_id).unwrap();
            assert_eq!((state.health, state.shield, state.flag), (150., 0., 0.));
            assert!(state.statuses.is_empty());
        }
        count += 1;
    }
    assert_eq!(count, 66);
    if let Some(dir) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
        std::fs::write(
            std::path::PathBuf::from(dir).join("pilot-properties.bin"),
            records,
        )
        .unwrap();
    }
}

#[test]
fn core_pickups_power_only_the_pilots_hold_and_keep_charge_after_landing() {
    use crate::network::{
        buildings::base::{battery_status, read_battery},
        codec::Writes,
        economy::payload::flight,
        units::write_carried_payload,
    };
    let mut data = Vec::new();
    let blocks = [306, 308, 313, 306];
    for core in 342..=344 {
        let (w, p) = pilot(core);
        data.write_b((core - 342) as u8 + 10).unwrap();
        data.write_b(1).unwrap();
        data.write_b(blocks.len() as u8).unwrap();
        for (n, b) in blocks.iter().copied().enumerate() {
            let site = insert_building(&w, 11 + n as i32, 10, b, 1);
            {
                let mut t = w.tiles.get_mut(&site).unwrap();
                t.health = crate::game::content::block_health(b);
                if b == 308 {
                    t.inventory = vec![(5, 2)];
                }
                if b == 306 {
                    read_battery(&mut t, if n == 0 { 0.0011 } else { 0.398 });
                }
            }
            assert_eq!(apply_request_build_payload(&w, &p, site).len(), 1);
            assert!(!w.tiles.contains_key(&site));
            data.write_s(b).unwrap();
        }
        let old_site = insert_building(&w, 11, 10, 306, 1);
        read_battery(&mut w.tiles.get_mut(&old_site).unwrap(), 0.865);
        let mut first = 0.;
        let mut last = 0.;
        for tick in 0..720 {
            w.wave_rules.write().unit_payload_update = tick < 47;
            let dt = [1., 0.5, 1.5, 0.75, 1.25][(tick + 1) % 5];
            flight::tick(&w, dt);
            let u = payload_carrier(&w, &p).unwrap();
            let state = w.player_profiles.get(&p.uuid).unwrap().clone();
            assert_eq!(u.payloads.len(), blocks.len());
            assert_eq!(state.payloads.len(), blocks.len());
            for (i, pay) in u.payloads.iter().enumerate() {
                let CarriedPayload::Build(b) = pay else {
                    unreachable!()
                };
                let CarriedPayload::Build(profile) = &state.payloads[i] else {
                    unreachable!()
                };
                assert_eq!(profile.tile.power_stored, b.tile.power_stored);
                let status = if b.tile.block == 306 {
                    battery_status(&b.tile)
                } else {
                    b.tile.power_stored
                };
                if i == 0 {
                    first = status;
                }
                if i == 3 {
                    last = status;
                }
                data.write_f(status).unwrap();
                if matches!(tick, 0 | 1 | 89 | 110 | 359 | 360 | 436 | 719) {
                    let mut bytes = Vec::new();
                    write_carried_payload(&mut bytes, pay).unwrap();
                    data.write_i(bytes.len() as i32).unwrap();
                    data.extend_from_slice(&bytes);
                }
            }
        }
        assert!(first > 0.0011 && last > 0.398);
        assert_eq!(battery_status(&w.tiles.get(&old_site).unwrap()), 0.865);
        for i in 0..4 {
            assert_eq!(
                apply_request_drop_payload(&w, &p, 80., 88. + 8. * i as f32).len(),
                1
            );
            let placed = w.tiles.get(&pos(10, 11 + i)).unwrap();
            assert_eq!(placed.block, blocks[3 - i as usize]);
            assert!(placed.modifiers.carried.is_none());
            if i == 0 {
                assert_eq!(battery_status(&placed), last);
            }
            if i == 3 {
                assert_eq!(battery_status(&placed), first);
            }
        }
        assert!(w.player_profiles.get(&p.uuid).unwrap().payloads.is_empty());
    }
    if let Some(dir) = std::env::var_os("OXIDE_AIR_POWER_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("air-pilots.bin"), data).unwrap();
    }
}
