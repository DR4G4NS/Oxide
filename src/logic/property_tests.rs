use super::*;
use crate::{
    game::content::{block_health, block_stats},
    network::{
        codec::Writes,
        world::{DynamicTile, TeamCore},
    },
};

fn property_tile(position: i32, block: i16) -> DynamicTile {
    DynamicTile {
        position,
        block,
        team: 1,
        occupied: vec![position],
        health: block_health(block),
        enabled: true,
        ..Default::default()
    }
}

fn read_number(value: SensorValue) -> f32 {
    match value {
        SensorValue::Num(x) => x as f32,
        _ => 0.,
    }
}

#[test]
fn building_properties_use_live_stacks_fluids_shields_and_batteries() {
    use crate::network::{core_inventory::core_block_capacity, economy::items_for_team_mut};
    let world = logic_test_world("properties");
    let pos = (16 << 16) | 16;
    let view = WorldView {
        world: &world,
        processor_pos: 0,
        out: &crate::network::outbound::NOOP,
    };
    let target = LVar::new_obj("", LObject::Building(pos));
    let mut data = vec![];
    let mut count = 0;
    let set = |prop, amount| view.set_prop(&prop, &target, &LVar::new_num("", amount));
    let read = |id| read_number(view.content_sensor(&target.objval, &id));
    for block in 0..447 {
        let stats = block_stats(block);
        if !stats.has_building {
            continue;
        }
        world.cores.clear();
        if core_block_capacity(block) > 0 {
            world.cores.insert(
                1,
                TeamCore {
                    position: pos,
                    block,
                    health: block_health(block),
                    max_health: block_health(block),
                },
            );
        }
        let mut tile = property_tile(pos, block);
        if block == 249 {
            crate::network::combat::force::set_force_broken(&mut tile, true);
            tile.output_liquid_amount = 0.375;
        }
        world.tiles.insert(pos, tile);
        data.write_s(block).unwrap();
        set(SetPropKey::Access(LAccess::Enabled), 0.);
        assert!(world.tiles.get(&pos).unwrap().enabled);
        data.write_bool(world.tiles.get(&pos).unwrap().enabled)
            .unwrap();
        for n in [-2., 3.625, 100000000.] {
            set(SetPropKey::Access(LAccess::TotalPower), n);
            let power = read_number(view.sensor(&target, LAccess::TotalPower));
            assert!(power >= 0. && power <= stats.power_capacity.max(0.));
            data.write_f(power).unwrap();
        }
        if block == 249 {
            for n in [-25., 0., 4.5, 50000.] {
                set(SetPropKey::Access(LAccess::Shield), n);
                data.write_f(world.tiles.get(&pos).unwrap().production_progress)
                    .unwrap();
                data.write_f(read_number(view.sensor(&target, LAccess::Shield)))
                    .unwrap();
            }
        }
        for item in 0..22i16 {
            *items_for_team_mut(&world, 1) = vec![0; 22];
            world.tiles.insert(pos, property_tile(pos, block));
            for n in [3.9, 20000., -1., 2., 0., 1.] {
                set(SetPropKey::Item(item), n);
                let stored = read(LObject::Item(item)) as i32;
                let total = read_number(view.sensor(&target, LAccess::TotalItems)) as i32;
                let ammo = world.tiles.get(&pos).unwrap().ammo_units;
                if crate::game::turrets::turret(block).is_some_and(|t| t.item_turret()) {
                    assert_eq!((stored, total), (0, 0));
                }
                if !stats.has_items {
                    assert_eq!((stored, total), (0, 0));
                }
                data.write_i(stored).unwrap();
                data.write_i(total).unwrap();
                data.write_f(ammo).unwrap();
            }
        }
        for liquid in 0..11i16 {
            let next = (liquid + 1) % 11;
            world.tiles.insert(pos, property_tile(pos, block));
            for (i, n) in [3.625, 20000., 2., 0.09375, 1.25, -1., 0.]
                .into_iter()
                .enumerate()
            {
                set(
                    SetPropKey::Liquid(if matches!(i, 2 | 4 | 6) { next } else { liquid }),
                    n,
                );
                data.write_f(read(LObject::Liquid(liquid))).unwrap();
                data.write_f(read(LObject::Liquid(next))).unwrap();
                data.write_f(world.tiles.get(&pos).unwrap().liquid_amount)
                    .unwrap();
            }
        }
        count += 1;
    }
    assert_eq!(count, 282);
    if let Some(path) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
        std::fs::write(std::path::Path::new(&path).join("properties.bin"), data).unwrap();
    }
}

#[test]
fn shared_setprop_reads_one_inventory_through_cores_and_linked_storage() {
    use crate::network::{
        buildings::construction::block_footprint, economy::inventory::items_for_owner_mut,
    };
    let mut data = vec![];
    let mut cases = 0;
    for team in [1u8, 2, 0] {
        for block in 339..=344 {
            for storage in 345..=348 {
                for burn in [false, true] {
                    let world = logic_test_world("shared-setprop");
                    crate::network::simulation::campaign::test_base(&world, "serpulo-170");
                    world.wave_rules.write().core_incinerates = burn;
                    world.wave_rules.write().only_deposit_core = true;
                    let center = (12 << 16) | 12;
                    let x = 12
                        + i32::from(block_stats(block).size) / 2
                        + 1
                        + (i32::from(block_stats(storage).size) - 1) / 2;
                    let neighbor = (x << 16) | 12;
                    let core = TeamCore {
                        position: center,
                        block,
                        health: block_health(block),
                        max_health: block_health(block),
                    };
                    world.cores.insert(team, core);
                    for (p, id) in [(center, block), (neighbor, storage)] {
                        let mut t = property_tile(p, id);
                        t.team = team;
                        t.occupied = block_footprint(&world, p, id).unwrap();
                        for cell in &t.occupied {
                            world.tile_footprint.insert(*cell, p);
                        }
                        world.tiles.insert(p, t);
                    }
                    let view = WorldView {
                        world: &world,
                        processor_pos: 0,
                        out: &crate::network::outbound::NOOP,
                    };
                    *items_for_owner_mut(&world, team) = vec![0; 22];
                    data.write_b(team).unwrap();
                    data.write_s(block).unwrap();
                    data.write_s(storage).unwrap();
                    data.write_bool(burn).unwrap();
                    for id in 0..22i16 {
                        let key = SetPropKey::Item(id);
                        for (p, value) in [
                            (center, 30.),
                            (neighbor, 30000.),
                            (center, 31000.),
                            (neighbor, 7.),
                            (center, -1.),
                            (center, 0.),
                            (neighbor, 0.),
                        ] {
                            view.set_prop(
                                &key,
                                &LVar::new_obj("", LObject::Building(p)),
                                &LVar::new_num("", value),
                            );
                            let mut stock = [0; 2];
                            for (i, address) in [center, neighbor].into_iter().enumerate() {
                                let amount = read_number(view.content_sensor(
                                    &LObject::Building(address),
                                    &LObject::Item(id),
                                )) as i32;
                                data.write_i(amount).unwrap();
                                stock[i] = amount;
                            }
                            let delta = world.game_state.extras.campaign.lock().bases
                                ["serpulo-170"]
                                .freight
                                .core_delta(id as usize);
                            data.write_i(delta).unwrap();
                            if storage <= 346 {
                                assert_eq!(stock[0], stock[1]);
                            }
                            cases += 1;
                        }
                    }
                    assert!(items_for_owner_mut(&world, team).iter().all(|&n| n == 0));
                }
            }
        }
    }
    assert_eq!(cases, 22176);
    if let Some(path) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&path).join("shared-properties.bin"),
            data,
        )
        .unwrap();
    }
}

fn fresh_unit(world: &crate::network::world::DynamicWorld, kind: i16) {
    world.enemies.insert(
        42,
        crate::network::world::EnemyUnit {
            id: 42,
            team: 1,
            unit_type: kind,
            status_effect: -1,
            health: 100.,
            ..Default::default()
        },
    );
}

#[test]
fn unit_properties_preserve_dynamic_fields_and_status_durations_in_seconds() {
    use crate::network::{
        units::unit_fields::{read_statuses, write_statuses},
        world::EnemyUnit,
    };
    let world = logic_test_world("unit-properties");
    let view = WorldView {
        world: &world,
        processor_pos: 0,
        out: &crate::network::outbound::NOOP,
    };
    let target = LVar::new_obj("", LObject::Unit(42));
    let mut data = vec![];
    let set =
        |key, value| view.set_prop(&SetPropKey::Access(key), &target, &LVar::new_num("", value));
    let mut frames = 0;
    for kind in 0..70 {
        data.write_s(kind).unwrap();
        fresh_unit(&world, kind);
        for amount in [12.25, -1.25, 1400.] {
            set(LAccess::Speed, amount);
            set(LAccess::Armor, amount * 2.);
            let unit = world.enemies.get(&42).unwrap().clone();
            let encoded = serde_json::to_vec(&unit).unwrap();
            let loaded: EnemyUnit = serde_json::from_slice(&encoded).unwrap();
            assert_eq!(loaded.statuses, unit.statuses);
            assert_eq!(loaded.status_duration, f32::MAX);
            assert_eq!(loaded.statuses.len(), 1);
            let mut bytes = vec![];
            write_statuses(
                &mut bytes,
                &loaded.statuses,
                loaded.status_effect,
                loaded.status_duration,
            )
            .unwrap();
            let mut input = bytes.as_slice();
            let restored = read_statuses(&mut input).unwrap();
            assert_eq!(restored, unit.statuses);
            assert!(input.is_empty());
            data.write_i(bytes.len() as i32).unwrap();
            data.extend(bytes);
            frames += 1;
        }
        for id in [2, -1, 260, 513] {
            set(LAccess::Team, f64::from(id));
            data.write_b(world.enemies.get(&42).unwrap().team).unwrap();
        }
        for obj in [LObject::Team(2), LObject::Null, LObject::Item(0)] {
            view.set_prop(
                &SetPropKey::Access(LAccess::Team),
                &target,
                &LVar::new_obj("", obj),
            );
            let id = world.enemies.get(&42).unwrap().team;
            assert_eq!(id, 2);
            data.write_b(id).unwrap();
        }
        for status in 0..=crate::game::status::STATUS_DYNAMIC {
            fresh_unit(&world, kind);
            for seconds in [3.5, 1.25, 5., 0.] {
                view.set_prop(
                    &SetPropKey::Status(status),
                    &target,
                    &LVar::new_num("", seconds),
                );
                let ticks = world
                    .enemies
                    .get(&42)
                    .unwrap()
                    .statuses
                    .iter()
                    .find(|s| s.effect == status)
                    .map_or(0., |s| s.time);
                let sensed =
                    read_number(view.content_sensor(&target.objval, &LObject::Status(status)));
                assert_eq!(sensed, ticks / 60.);
                data.write_f(ticks).unwrap();
                data.write_f(sensed).unwrap();
            }
            assert!(world.enemies.get(&42).unwrap().statuses.is_empty());
        }
    }
    assert_eq!(frames, 210);
    if let Some(path) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&path).join("unit-properties.bin"),
            data,
        )
        .unwrap();
    }
}

#[test]
fn privileged_setprop_accepts_typed_status_keys_and_runtime_content() {
    let world = logic_test_world("typed-setprop");
    fresh_unit(&world, 0);
    let view = WorldView {
        world: &world,
        processor_pos: 0,
        out: &crate::network::outbound::NOOP,
    };
    let program = compile(
        "ubind @dagger
set effect @status-burning
setprop effect @unit 7
setprop @status-burning @unit 3
sensor duration @unit effect
print duration
set drop @lead
setprop drop @unit 4
sensor cargo @unit @lead
print cargo
end",
    )
    .unwrap();
    let mut state = ExecutorState::new(program, vec![]);
    state.privileged = true;
    state.run_tick(Some(&view), 11);
    assert_eq!(state.text_buffer, "34");
}

#[test]
fn processor_payload_type_pushes_pops_and_checks_all_items_for_eight_carriers() {
    use crate::network::{economy::payload_used, units::controller::write_carried_payload};
    let world = logic_test_world("payload-type");
    let view = WorldView {
        world: &world,
        processor_pos: 0,
        out: &crate::network::outbound::NOOP,
    };
    let target = LVar::new_obj("", LObject::Unit(42));
    let set = |obj| {
        view.set_prop(
            &SetPropKey::Access(LAccess::PayloadType),
            &target,
            &LVar::new_obj("", obj),
        )
    };
    let mut data = vec![];
    let mut count = 0;
    let mut admitted = 0;
    for kind in [22, 23, 24, 52, 54, 58, 59, 60] {
        for occupied in [false, true] {
            for obj in (0..447i16)
                .map(LObject::Block)
                .chain((0..70i16).map(LObject::UnitType))
            {
                fresh_unit(&world, kind);
                if occupied {
                    set(LObject::Block(216));
                }
                set(obj.clone());
                let read = world.enemies.get(&42).unwrap().clone();
                let accepted = read.payloads.len() > usize::from(occupied);
                data.write_bool(accepted).unwrap();
                data.write_b(read.payloads.len() as u8).unwrap();
                data.write_f(payload_used(&read)).unwrap();
                data.write_f(read_number(view.content_sensor(&target.objval, &obj)))
                    .unwrap();
                if accepted {
                    assert_eq!(
                        view.sensor(&target, LAccess::PayloadType),
                        SensorValue::Obj(obj)
                    );
                    let mut bytes = vec![];
                    write_carried_payload(&mut bytes, read.payloads.last().unwrap()).unwrap();
                    data.write_i(bytes.len() as i32).unwrap();
                    data.extend(bytes);
                    admitted += 1;
                }
                set(LObject::Null);
                let after = world.enemies.get(&42).unwrap().payloads.len();
                assert_eq!(after, read.payloads.len().saturating_sub(1));
                data.write_b(after as u8).unwrap();
                count += 1;
            }
        }
    }
    assert_eq!((count, admitted), (8272, 3093));
    if let Some(path) = std::env::var_os("OXIDE_LOGIC_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&path).join("cargo-properties.bin"),
            data,
        )
        .unwrap();
    }
}

#[test]
fn disrupt_can_keep_thirty_six_walls_in_a_save_without_exceeding_capacity() {
    assert_eq!(crate::network::economy::payload::payload_used(&crate::network::world::EnemyUnit::default()).to_bits(), 0);
    use crate::network::{
        units::controller::write_carried_payload, wire::persistence::sanitize_unit_payloads,
        world::CarriedPayload,
    };
    let world = logic_test_world("full-payload");
    let view = WorldView {
        world: &world,
        processor_pos: 0,
        out: &crate::network::outbound::NOOP,
    };
    let unit =
        crate::network::economy::create_unit_for_block(&world, &property_tile(0, 339), 54).unwrap();
    let id = unit.id;
    let target = LVar::new_obj("", LObject::Unit(id));
    world.enemies.insert(id, unit);
    for _ in 0..37 {
        view.set_prop(
            &SetPropKey::Access(LAccess::PayloadType),
            &target,
            &LVar::new_obj("", LObject::Block(216)),
        );
    }
    let u = world.enemies.get(&id).unwrap().clone();
    assert_eq!(u.payloads.len(), 36);
    let json = serde_json::to_vec(&u).unwrap();
    let mut restored = serde_json::from_slice(&json).unwrap();
    assert!(sanitize_unit_payloads(
        &mut restored,
        &mut Default::default(),
        0
    ));
    assert_eq!(restored.payloads.len(), 36);
    let mut data = vec![];
    write_carried_payload(&mut data, &CarriedPayload::Unit(restored.clone())).unwrap();
    let mut cursor = std::io::Cursor::new(data.as_slice());
    let Some(CarriedPayload::Unit(again)) =
        crate::engine::save_io::read_carried_payload(&mut cursor).unwrap()
    else {
        panic!("carrier");
    };
    assert_eq!(cursor.position() as usize, data.len());
    assert_eq!(again.payloads.len(), 36);
    restored.payloads.push(restored.payloads[0].clone());
    assert!(!sanitize_unit_payloads(
        &mut restored,
        &mut Default::default(),
        0
    ));
}

#[test]
fn draining_mixer_output_does_not_restore_the_legacy_balance() {
    use crate::network::{
        buildings::{activity::simulate_active_buildings, base::set_liquid},
        economy::stored_liquid_amount,
        outbound::NOOP,
    };
    let world = logic_test_world("empty-mixer");
    let pos = (16 << 16) | 16;
    let mut t = property_tile(pos, 189);
    // Load the old slot-only shape and upgrade through an actual cycle.
    t.output_liquid_amount = 6.5;
    world.tiles.insert(pos, t);
    let advance = || {
        simulate_active_buildings(
            &world,
            &NOOP,
            1.,
            &std::collections::HashMap::from([(pos, 1.)]),
        );
    };
    advance();
    let view = WorldView {
        world: &world,
        processor_pos: 0,
        out: &NOOP,
    };
    let target = LVar::new_obj("", LObject::Building(pos));
    let amount = || read_number(view.content_sensor(&target.objval, &LObject::Liquid(3)));
    assert_eq!(amount(), 6.5);
    view.set_prop(&SetPropKey::Liquid(3), &target, &LVar::new_num("", 0.));
    assert_eq!(amount(), 0.);
    assert_eq!(world.tiles.get(&pos).unwrap().output_liquid_amount, 0.);
    set_liquid(&mut world.tiles.get_mut(&pos).unwrap(), 0, 3.);
    advance();
    assert_eq!(amount(), 0.);
    assert_eq!(stored_liquid_amount(&world.tiles.get(&pos).unwrap(), 0), 3.);
}
