use super::{ducts::record, erekir_test_world, erekir_tile};
use crate::{
    game::content::{block_health, block_stats},
    network::{
        buildings::{base, block_footprint, payload_loader, turret},
        codec::{Reads, Writes},
        economy::{
            effective_power_role, initialize_received_unit_payload, offset_position_by,
            update_liquid_network,
        },
        outbound::NOOP,
        simulation::simulate_payload_loaders,
        units::controller::write_carried_payload,
        world::{CarriedBuildPayload, CarriedPayload, DynamicTile},
    },
};
use std::collections::HashMap;
const AT: i32 = (16 << 16) | 16;

fn held(mut inner: DynamicTile) -> CarriedPayload {
    inner.health = block_health(inner.block);
    CarriedPayload::Build(CarriedBuildPayload {
        tile: inner,
        version: 0,
        sync: vec![],
    })
}

fn sample(data: &mut Vec<u8>, loader: i16, id: i16, mode: i32, outlet: Option<i16>) {
    let world = erekir_test_world();
    let mut t = erekir_tile(AT, loader, (mode % 4) as u8);
    t.occupied = block_footprint(&world, AT, loader).unwrap();
    let mut inner = erekir_tile(0, id, 0);
    let s = block_stats(id);
    if s.buffered_power {
        base::read_battery(&mut inner, if loader == 408 { 0.875 } else { 0.125 });
    } else if s.has_items {
        if loader == 408 {
            t.inventory = vec![(9, 45), (3, 39)];
            inner.inventory = vec![(3, s.item_capacity - 31)];
        } else {
            inner.inventory = vec![(9, 45), (3, 39)];
        }
    } else if s.has_liquids {
        if loader == 408 {
            turret::set_liquid(&mut t, 0, 83.);
            turret::set_liquid(&mut inner, 0, s.liquid_capacity - 65.);
        } else {
            turret::set_liquid(&mut inner, outlet.unwrap_or(0), 83.);
        }
    }
    t.payload = Some(Box::new(held(inner)));
    initialize_received_unit_payload(&mut t, 120., 112., 0.);
    data.write_s(id).unwrap();
    data.write_b(t.rotation).unwrap();
    data.write_s(outlet.unwrap_or(-1)).unwrap();
    let target = offset_position_by(AT, t.rotation + 1, 2);
    if outlet.is_some() {
        let mut sink = erekir_tile(target, 289, 0);
        sink.occupied = vec![target];
        sink.health = block_health(sink.block);
        sink.enabled = false;
        world.tiles.insert(target, sink);
    }
    world.tiles.insert(AT, t);
    let mut production = super::campaign::Production::start(&world);
    let mut arrived = false;
    let mut now = 240.;
    let mut exported = false;
    for tick in 1..=600 {
        let dt = [0.5, 1., 1.25, 1.5, 2.][(tick + mode) as usize % 5];
        now += dt;
        *world.game_state.simulation_time.write() = now;
        let supply = match (tick + mode * 11) % 133 {
            0..=13 => 0.,
            14..=49 => 0.5,
            _ => 1.,
        };
        let enabled = (tick + mode * 13) % 157 > 19;
        let boost = (tick + mode * 7) % 117 >= 73;
        {
            let mut t = world.tiles.get_mut(&AT).unwrap();
            t.power_stored = supply;
            t.enabled = enabled;
            if boost && block_stats(loader).can_overdrive {
                t.modifiers.apply_boost(1.5, 2.);
            }
            t.modifiers.update(dt);
        }
        let power = HashMap::from([(AT, supply)]);
        if let Some(liquid) = outlet {
            if tick % 117 == 0 {
                let mut sink = world.tiles.get_mut(&target).unwrap();
                let amount = (sink.liquid_amount - 8.).max(0.);
                base::set_liquid(&mut sink, liquid, amount);
            }
            // The world first updates pipes and then processes payloads.
            update_liquid_network(&world, &NOOP, dt, &power);
        }
        simulate_payload_loaders(&world, &NOOP, dt, &power);
        let t = world.tiles.get(&AT).unwrap().clone();
        exported |= payload_loader::should_export(&t);
        data.write_f(dt).unwrap();
        data.write_f(supply).unwrap();
        data.write_bool(enabled).unwrap();
        data.write_bool(boost).unwrap();
        data.write_bool(payload_loader::should_export(&t)).unwrap();
        data.write_f(t.output_liquid_amount).unwrap();
        let role = effective_power_role(&world, &t, dt).unwrap();
        data.write_f(role.demand).unwrap();
        record(data, &world, AT, tick);
        if outlet.is_some() {
            let amount = world.tiles.get(&target).unwrap().liquid_amount;
            if t.liquid_amount > 0.0001 && !arrived {
                assert!(amount > 0., "unloaded liquid missed its first transfer");
                arrived = true;
            }
            data.write_f(amount).unwrap();
            record(data, &world, target, tick);
        }
        production.record(&world, data);
        if tick % 139 == 0 {
            let chunk =
                crate::engine::save_io::write_msav_building_chunk_for_version(&t, 13).unwrap();
            let mut body = vec![];
            crate::network::buildings::snapshot::encode_dynamic_tile_sync(
                &mut body,
                &t,
                &power,
                Some(&world),
            )
            .unwrap();
            assert_eq!(body, chunk[5..]);
            let checkpoint = serde_json::to_vec(&t).unwrap();
            world
                .tiles
                .insert(AT, serde_json::from_slice(&checkpoint).unwrap());
        }
    }
    assert!(outlet.is_none() || arrived);
    assert!(exported, "loader {loader} inner {id}");
}

/// The carrier may be switched off while the tank inside is enabled.
/// Exercise the real receiving/update paths, including the unit rule.
fn contents(data: &mut Vec<u8>) {
    use crate::network::{
        buildings::payload_conveyor,
        economy::payload::flight,
        simulation::{
            simulate_payload_conveyors, simulate_payload_deconstructors,
            simulate_payload_mass_drivers,
        },
    };
    let tanks = [289, 290, 291, 299, 300, 301];
    let handlers = (398..=405).chain([408, 409]).map(|id| (id, 289));
    for (holder, tank) in tanks.into_iter().map(|tank| (0, tank)).chain(handlers) {
        for mode in 0..6 {
            let world = erekir_test_world();
            let mut production = super::campaign::Production::start(&world);
            let team = if mode == 1 { 2 } else { 1 };
            world.wave_rules.write().unit_payload_update = mode != 4;
            let mut cargo = erekir_tile(0, tank, 0);
            cargo.team = team;
            cargo.enabled = mode != 3;
            base::set_liquid(&mut cargo, 2, if mode == 2 { 0.0001 } else { 7. });
            if holder == 0 {
                let mut hold = vec![held(cargo)];
                flight::advance_hold(&world, &mut hold, (120., 112., 0.), 1.);
                assert_eq!(hold.len(), 1);
            } else {
                let mut t = erekir_tile(AT, holder, 0);
                t.occupied = block_footprint(&world, AT, holder).unwrap();
                t.team = team;
                t.enabled = mode != 5;
                t.payload = Some(Box::new(held(cargo)));
                if holder <= 401 {
                    payload_conveyor::receive(&mut t, Some((120., 112.)), 0.);
                } else {
                    initialize_received_unit_payload(&mut t, 120., 112., 0.);
                }
                world.tiles.insert(AT, t);
                let power = HashMap::new();
                match holder {
                    398..=401 => simulate_payload_conveyors(&world, &NOOP, 1.),
                    402..=403 => simulate_payload_mass_drivers(&world, &NOOP, 1., &power),
                    404..=405 => simulate_payload_deconstructors(&world, &NOOP, 1., &power),
                    _ => simulate_payload_loaders(&world, &NOOP, 1., &power),
                };
            }
            let discovered = world.game_state.extras.campaign.lock().has("oil");
            assert_eq!(
                discovered,
                mode == 0 || mode == 5 || (holder != 0 && mode == 4),
                "holder={holder} tank={tank} mode={mode}"
            );
            data.write_s(holder).unwrap();
            data.write_s(tank).unwrap();
            data.write_b(mode).unwrap();
            production.record(&world, data);
        }
    }
}

#[test]
fn a_payload_unloader_with_only_residual_liquid_retries_without_spurious_updates() {
    let world = erekir_test_world();
    let mut unloader = erekir_tile(AT, 409, 0);
    unloader.occupied = block_footprint(&world, AT, 409).unwrap();
    base::set_liquid(&mut unloader, 3, 12.);
    world.tiles.insert(AT, unloader);
    let power = HashMap::new();
    let step = || simulate_payload_loaders(&world, &NOOP, 1., &power);
    assert!(!step());
    let pos = offset_position_by(AT, 2, 2);
    let mut router = erekir_tile(pos, 289, 0);
    router.occupied = vec![pos];
    world.tiles.insert(pos, router);
    assert!(!update_liquid_network(&world, &NOOP, 1., &power));
    assert!(step());
    assert_eq!(world.tiles.get(&AT).unwrap().liquid_amount, 6.);
    assert_eq!(world.tiles.get(&pos).unwrap().liquid_amount, 6.);
}

#[test]
fn payload_loaders_handle_materials_and_preserve_the_power_fraction_on_roundtrip() {
    let mut data = Vec::new();
    for loader in [408, 409] {
        for id in 0..447 {
            if block_stats(id).has_building {
                let item = held(erekir_tile(0, id, 0));
                data.write_bool(payload_loader::accepts(loader, &item))
                    .unwrap();
            }
        }
        for (i, id) in [290, 291, 300, 301, 306, 307, 317, 318, 345, 346, 347, 348]
            .into_iter()
            .enumerate()
        {
            sample(&mut data, loader, id, i as i32, None);
        }
    }
    for (i, (block, liquid)) in [(290, 2), (291, 3), (300, 6), (301, 5)]
        .into_iter()
        .enumerate()
    {
        sample(&mut data, 409, block, i as i32, Some(liquid));
    }
    contents(&mut data);
    for id in [306, 307, 317, 318] {
        for n in 0..=257 {
            let mut item = erekir_tile(0, id, 0);
            let fraction = n as f32 / 257.;
            base::read_battery(&mut item, fraction);
            let mut raw = vec![];
            write_carried_payload(&mut raw, &held(item)).unwrap();
            let mut cursor = std::io::Cursor::new(raw.as_slice());
            let value = crate::engine::save_io::read_carried_payload(&mut cursor)
                .unwrap()
                .unwrap();
            let CarriedPayload::Build(b) = value else {
                unreachable!()
            };
            assert_eq!(
                b.tile.power_stored,
                fraction * block_stats(id).power_capacity
            );
            assert_eq!(base::battery_status(&b.tile), fraction);
            assert!(cursor.read_b().is_err());
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("payload-loaders.bin"), data).unwrap();
    }
}
