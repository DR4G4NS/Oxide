use super::{ducts::record, erekir_test_world, erekir_tile};
use crate::{
    game::{
        building::CONSTRUCTION,
        content::{block_build_time, block_requirements, block_stats},
    },
    network::{
        buildings::{
            block_footprint,
            payload_production::{accepts, allowed, fresh_build},
        },
        codec::Writes,
        economy::{
            initialize_received_unit_payload, inventory_add, inventory_count, inventory_remove,
            should_consume_power,
        },
        outbound::NOOP,
        simulation::{simulate_payload_constructors, simulate_payload_deconstructors},
        world::{CarriedPayload, DynamicTile},
    },
};
use std::collections::HashMap;
const AT: i32 = (16 << 16) | 16;

fn selection(block: i16) -> Vec<u8> {
    let [h, l] = block.to_be_bytes();
    vec![5, 1, h, l]
}

fn filters(out: &mut Vec<u8>) {
    let world = erekir_test_world();
    for planet in ["serpulo", "erekir", "sun"] {
        for mode in 0..5 {
            {
                let mut r = world.wave_rules.write();
                r.planet = planet.into();
                r.infinite_resources = mode == 1 || mode == 3;
                r.editor = mode == 3;
                r.fog = mode == 2 || mode == 3;
                r.block_whitelist = mode == 4;
                r.banned_blocks = vec![236, 307, 397];
            }
            for id in [406, 407] {
                for block in 0..447 {
                    out.write_bool(allowed(&world, id, &selection(block)))
                        .unwrap();
                }
            }
        }
    }
    for producer in [404, 405] {
        let mut t = erekir_tile(AT, producer, 0);
        for n in [0, 25, 93, 99, 250, 315] {
            t.inventory = (0..22).map(|id| (id, n)).collect();
            for cost in [0.5, 1., 2.] {
                world.wave_rules.write().build_cost_multiplier = cost;
                for id in 0..447 {
                    if !block_stats(id).has_building {
                        continue;
                    }
                    let cargo = fresh_build(&world, 1, id).unwrap();
                    for local in [false, true] {
                        out.write_bool(accepts(&world, &t, local, &cargo)).unwrap();
                    }
                }
            }
        }
    }
}
fn unit_entry(out: &mut Vec<u8>) {
    let world = erekir_test_world();
    for id in [380, 389, 393, 402, 403, 404, 405, 417] {
        let mut holder = erekir_tile(AT, id, 0);
        holder.occupied = block_footprint(&world, AT, id).unwrap();
        for kind in [0, 1, 2, 4, 15, 20, 38, 39, 43, 49] {
            for elevation in [0., 1.] {
                for (dx, dy) in [
                    (0., 0.),
                    (-12., 0.),
                    (12., 0.),
                    (20., 4.),
                    (21., 4.),
                    (23., 2.),
                    (29., 4.),
                    (33., 0.),
                    (48., 0.),
                ] {
                    let mut unit = super::ground_unit_on_tile(21, kind, AT, 100., elevation);
                    unit.x = 128. + dx;
                    unit.y = 128. + dy;
                    unit.team = 1;
                    world.tiles.insert(AT, holder.clone());
                    world.enemies.insert(21, unit);
                    world.unit_orders.insert(
                        21,
                        crate::network::world::UnitOrder {
                            unit_id: 21,
                            command: 5,
                            target_kind: 1,
                            target_id: AT,
                            ..Default::default()
                        },
                    );
                    let entered =
                        crate::network::economy::simulate_unit_payload_entries(&world, &NOOP, 1.);
                    out.write_bool(entered).unwrap();
                    assert_eq!(world.tiles.get(&AT).unwrap().payload.is_some(), entered);
                    assert_eq!(world.enemies.contains_key(&21), !entered);
                }
            }
        }
    }
}

#[test]
fn enter_payload_waits_for_space_and_keeps_only_one_unit() {
    let world = erekir_test_world();
    let mut holder = erekir_tile(AT, 404, 0);
    holder.payload = Some(Box::new(fresh_build(&world, 1, 216).unwrap()));
    world.tiles.insert(AT, holder);
    let mut unit = super::ground_unit_on_tile(41, 0, AT, 100., 0.);
    unit.x = 128.;
    unit.y = 128.;
    unit.team = 1;
    world.enemies.insert(41, unit.clone());
    world.unit_orders.insert(
        41,
        crate::network::world::UnitOrder {
            unit_id: 41,
            command: 5,
            target_kind: 1,
            target_id: AT,
            target_x: Some(128.),
            target_y: Some(128.),
            ..Default::default()
        },
    );
    // Waiting is an active controller step. A full holder cannot
    // make the unit abandon its order or accelerate toward another tile.
    for _ in 0..60 {
        assert!(crate::network::units::apply_ordered_unit_movement(
            &world, &unit, 1.
        ));
        unit = world.enemies.get(&41).unwrap().clone();
        assert_eq!(
            (unit.x, unit.y, unit.velocity_x, unit.velocity_y),
            (128., 128., 0., 0.)
        );
        assert_eq!(world.unit_orders.get(&41).unwrap().target_id, AT);
    }
    assert!(!crate::network::economy::simulate_unit_payload_entries(
        &world, &NOOP, 1.
    ));
    assert_eq!(world.unit_orders.get(&41).unwrap().target_id, AT);
    world.tiles.get_mut(&AT).unwrap().payload = None;
    assert!(crate::network::units::apply_ordered_unit_movement(
        &world, &unit, 1.
    ));
    assert!(!world.enemies.contains_key(&41));
    assert!(!world.game_state.extras.entry_targets.contains_key(&41));
    assert!(!crate::network::economy::simulate_unit_payload_entries(
        &world, &NOOP, 1.
    ));
    assert!(
        matches!(world.tiles.get(&AT).unwrap().payload.as_deref(),Some(CarriedPayload::Unit(u)) if u.id==41)
    );
}

fn fill(t: &mut DynamicTile, id: i16, cost: f32) {
    for &(k, n) in block_requirements(id) {
        inventory_add(&mut t.inventory, k as i16, (n as f32 * cost).ceil() as i32);
    }
}

fn sample(out: &mut Vec<u8>, id: i16, item: i16, mode: i32, steps: i32) {
    let world = erekir_test_world();
    let rotation = if id >= 406 { (mode % 4) as u8 } else { 0 };
    let mut t = erekir_tile(AT, id, rotation);
    t.occupied = block_footprint(&world, AT, id).unwrap();
    let cost = [1., 0.75, 1.25, 2.][mode as usize % 4];
    world.wave_rules.write().build_cost_multiplier = cost;
    out.write_s(id).unwrap();
    out.write_s(item).unwrap();
    out.write_f(cost).unwrap();
    out.write_b(rotation).unwrap();
    out.write_i(steps).unwrap();
    let mut missing = None;
    if id >= 406 {
        t.config = selection(item);
        fill(&mut t, item, cost);
        if steps <= 3 {
            t.production_progress = block_build_time(item) - 0.25;
        } else {
            let first = block_requirements(item)[0].0 as i16;
            assert!(inventory_remove(&mut t.inventory, first, 1));
            missing = Some(first);
        }
        out.write_f(t.production_progress).unwrap();
    } else if item < 0 {
        let kind = -item - 1;
        let mut unit = super::ground_unit_on_tile(520, kind, AT, 99., 0.);
        unit.team = 1;
        unit.x = 120.;
        unit.y = 120.;
        unit.rotation = 251.;
        world.tiles.insert(AT, t);
        world.register_unit_group(520);
        world.enemies.insert(520, unit);
        world.unit_orders.insert(
            520,
            crate::network::world::UnitOrder {
                unit_id: 520,
                command: 5,
                target_kind: 1,
                target_id: AT,
                ..Default::default()
            },
        );
        assert!(crate::network::economy::simulate_unit_payload_entries(
            &world, &NOOP, 1.
        ));
        assert!(!world.enemies.contains_key(&520));
        assert!(!world.unit_orders.contains_key(&520));
        assert!(!world.unit_group_order.lock().contains(&520));
        t = world.tiles.remove(&AT).unwrap().1;
        let cargo = t.payload.as_deref().unwrap();
        crate::network::units::controller::write_carried_payload(out, cargo).unwrap();
        world.wave_rules.write().unit_cost_multiplier = cost;
        world
            .wave_rules
            .write()
            .team_rules
            .entry(1)
            .or_default()
            .unit_cost_multiplier = 0.75;
    } else {
        let mut cargo = fresh_build(&world, 1, item).unwrap();
        if let CarriedPayload::Build(b) = &mut cargo {
            b.sync.clear();
        }
        t.payload = Some(Box::new(cargo));
        initialize_received_unit_payload(&mut t, 112., 120., 0.);
    }
    world.tiles.insert(AT, t);
    *world.game_state.simulation_time.write() = 240.;
    world
        .game_state
        .extras
        .destruction
        .lock()
        .rand
        .set_seed(12485);
    let mut completed = false;
    for tick in 1..=steps {
        let dt = if steps <= 3 {
            1.
        } else {
            [0.5, 1., 1.25, 1.5, 2.][(tick + mode) as usize % 5]
        };
        *world.game_state.simulation_time.write() += dt;
        let supply = if steps <= 3 {
            1.
        } else {
            match (tick + mode * 11) % 133 {
                0..=13 => 0.,
                14..=49 => 0.5,
                _ => 1.,
            }
        };
        let enabled = steps <= 3 || (tick + mode * 13) % 157 > 19;
        let boost = steps > 3 && (tick + mode * 7) % 117 >= 73;
        let restore = if tick == 47 {
            missing.unwrap_or(-1)
        } else {
            -1
        };
        out.write_f(dt).unwrap();
        out.write_f(supply).unwrap();
        out.write_bool(enabled).unwrap();
        out.write_bool(boost).unwrap();
        out.write_s(restore).unwrap();
        let before = {
            let mut live = world.tiles.get_mut(&AT).unwrap();
            live.power_stored = supply;
            live.enabled = enabled;
            if restore >= 0 {
                inventory_add(&mut live.inventory, restore, 1);
            }
            if boost && block_stats(id).can_overdrive {
                live.modifiers.apply_boost(1.5, 2.);
            }
            live.modifiers.update(dt);
            live.clone()
        };
        out.write_bool(should_consume_power(&world, &before))
            .unwrap();
        let power = HashMap::from([(AT, supply)]);
        if id >= 406 {
            simulate_payload_constructors(&world, &NOOP, dt, &power);
        } else {
            simulate_payload_deconstructors(&world, &NOOP, dt, &power);
        }
        let live = world.tiles.get(&AT).unwrap().clone();
        if id < 406 && item == 347 && tick == 1 {
            let Some(CarriedPayload::Build(b)) = live.payload.as_deref() else {
                panic!("missing incoming container");
            };
            assert_eq!(b.tile.modifiers.storage_efficiency, [255; 2]);
        }
        completed |= live.payload.is_some() == (id >= 406);
        record(out, &world, AT, tick);
        if tick % 113 == 0 {
            let mut saved = Vec::new();
            crate::network::buildings::snapshot::encode_dynamic_tile_sync(
                &mut saved,
                &live,
                &power,
                Some(&world),
            )
            .unwrap();
            assert_eq!(
                crate::engine::save_io::write_building_all_body(&live).unwrap(),
                saved
            );
            let json = serde_json::to_vec(&live).unwrap();
            world
                .tiles
                .insert(AT, serde_json::from_slice(&json).unwrap());
        }
    }
    assert!(completed, "producer {id} cargo {item}");
    if id >= 406 {
        let live = world.tiles.get(&AT).unwrap();
        assert!(block_requirements(item)
            .iter()
            .all(|&(id, _)| inventory_count(&live.inventory, id as i16) == 0));
    }
}

#[test]
fn constructor_filters_cost_and_fractional_refunds_survive_crossing_snapshots() {
    let mut out = Vec::new();
    filters(&mut out);
    unit_entry(&mut out);
    for entry in CONSTRUCTION {
        assert_eq!(entry.build_time, block_build_time(entry.block));
        sample(&mut out, entry.producer, entry.block, 0, 2);
    }
    for (i, (id, item)) in [
        (406, 236),
        (406, 238),
        (406, 241),
        (406, 243),
        (406, 300),
        (406, 317),
        (406, 347),
        (407, 307),
        (407, 301),
        (407, 348),
        (404, 216),
        (404, 236),
        (404, 347),
        (404, 307),
        (404, 317),
        (405, 243),
        (405, 301),
        (405, 348),
        (404, -1),
        (404, -16),
        (404, -21),
        (404, -39),
        (405, -40),
        (405, -44),
        (405, -50),
    ]
    .into_iter()
    .enumerate()
    {
        sample(&mut out, id, item, i as i32, 720);
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join("payload-production.bin"),
            out,
        )
        .unwrap();
    }
}
