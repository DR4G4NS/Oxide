//! Work the same site in both directions, including a full or imported
//! core. The JAR checks the fractional and integer balances after each call.
use super::*;
use crate::{
    game::content::{block_health, block_requirements},
    network::{
        buildings::construction::{block_footprint, rebuild_footprints, work},
        codec::Writes,
        core_inventory::core_item_capacity,
        wire::persistence::apply_loaded_tiles,
    },
    state::strategy::UnitBuildPlan,
};

fn record_site(w: &DynamicWorld, out: &mut Vec<u8>) {
    let t = w.tiles.get(&ORIGIN).unwrap().clone();
    assert_eq!(t.stored_amount, WALL as i32);
    assert_eq!(t.payload_accum.len(), 6);
    out.write_f(t.production_progress).unwrap();
    let stock = w.game_state.core_items.read();
    for (&(item, _), row) in block_requirements(WALL)
        .iter()
        .zip(t.payload_accum.as_chunks::<3>().0)
    {
        out.write_i(stock[item]).unwrap();
        out.write_f(row[0]).unwrap();
        out.write_f(row[1]).unwrap();
        out.write_i(row[2] as i32).unwrap();
    }
}

#[test]
fn construction_reversals_preserve_fractional_and_signed_material_balances() {
    let admin = test_admin();
    let mut data = Vec::new();
    for worker in [false, true] {
        for start in 0..3 {
            for extra in [-40, 0, 17] {
                let (w, mut builder, build, remove) = setup();
                let events = Events::default();
                let capacity = core_item_capacity(&w, 1);
                assert!(capacity > 40);
                data.write_i(capacity).unwrap();
                if start == 0 {
                    w.tiles.insert(
                        ORIGIN,
                        DynamicTile {
                            position: ORIGIN,
                            team: 1,
                            block: WALL,
                            health: block_health(WALL),
                            occupied: block_footprint(&w, ORIGIN, WALL).unwrap(),
                            config: vec![0],
                            ..Default::default()
                        },
                    );
                    rebuild_footprints(&w);
                } else {
                    apply_build_plans(
                        &mut builder,
                        std::slice::from_ref(&build),
                        &w,
                        &events,
                        &admin,
                        true,
                    )
                    .unwrap();
                    for _ in 0..240 {
                        simulate_constructions(&w, &events, 1.);
                    }
                    if start == 2 {
                        let bytes = crate::engine::msav_roundtrip::save_msav_world(&w).unwrap();
                        let loaded =
                            crate::engine::msav_roundtrip::load_msav_world(&bytes, "site").unwrap();
                        let t = loaded.tiles.get(&ORIGIN).unwrap().clone();
                        w.tiles.insert(ORIGIN, t);
                    }
                }
                if worker {
                    w.pending_builds.clear();
                }
                let u = EnemyUnit {
                    team: 1,
                    id: 432011,
                    unit_type: 0,
                    x: builder.x,
                    y: builder.y,
                    ..Default::default()
                };
                w.game_state.core_items.write().fill(capacity + extra);
                for tick in 1..=288 {
                    let breaking = matches!(tick,1..=117|191..=231);
                    if worker {
                        let p = UnitBuildPlan {
                            breaking,
                            position: ORIGIN,
                            block: WALL,
                            rotation: 0,
                            config: vec![0],
                        };
                        assert!(
                            matches!(
                                work::advance(&w, &events, &u, &p, 0.5),
                                work::Progress::Building
                            ),
                            "start={start} tick={tick}"
                        );
                    } else {
                        let request = if breaking { &remove } else { &build };
                        apply_build_plans(
                            &mut builder,
                            std::slice::from_ref(request),
                            &w,
                            &events,
                            &admin,
                            true,
                        )
                        .unwrap();
                        simulate_constructions(&w, &events, 1.);
                        simulate_breaks(&w, &events, 1.);
                    }
                    record_site(&w, &mut data);
                    if matches!(tick, 115 | 188 | 225) {
                        let saved = checkpoint_roundtrip(&w, "reversals");
                        assert!(saved.tiles.contains_key(&ORIGIN));
                        apply_loaded_tiles(&w, &saved);
                    }
                    if tick == 117 && extra > 0 {
                        // Native read keeps the already accrued quantities.
                        // That wall has yet to yield an integer refund.
                        let expected = if start == 2 {
                            capacity + extra
                        } else {
                            capacity
                        };
                        assert_eq!(w.game_state.core_items.read()[10], expected);
                    }
                }
            }
        }
    }
    fixture("site-ledgers.bin", &data);
}

#[test]
fn demolition_sensor_is_cleared_at_the_sites_turn_in_building_order() {
    use crate::logic::{LObject, LogicContainer};
    use crate::network::world::stamp_new_building;
    let (world, owner, _, _) = setup();
    let out = Events::default();
    let mut trace = Vec::new();
    let code = concat!(
        "getblock building site 44 104\n",
        "sensor demolishing site @breaking\n",
        "sensor fraction site @progress\n",
        "sensor output site @building\nend"
    );
    trace.write_utf(code).unwrap();
    let config = LogicContainer {
        source: code.into(),
        ..Default::default()
    }
    .compress()
    .unwrap();
    let before = (39 << 16) | 104;
    let after = (49 << 16) | 104;
    let install = |position| {
        let mut tile = DynamicTile {
            position,
            block: 443,
            team: 1,
            enabled: true,
            occupied: vec![position],
            config: config.clone(),
            ..Default::default()
        };
        stamp_new_building(&world, &mut tile);
        world.tile_footprint.insert(position, position);
        world.tiles.insert(position, tile);
    };
    install(before);
    world.tiles.insert(
        ORIGIN,
        DynamicTile {
            position: ORIGIN,
            team: 1,
            block: WALL,
            health: block_health(WALL),
            occupied: block_footprint(&world, ORIGIN, WALL).unwrap(),
            config: vec![0],
            ..Default::default()
        },
    );
    rebuild_footprints(&world);
    let worker = EnemyUnit {
        team: 1,
        id: 432011,
        unit_type: 0,
        x: owner.x,
        y: owner.y,
        ..Default::default()
    };
    let mut readings = [0_i32; 2];
    for tick in 0..=96 {
        let stage = tick % 8;
        let breaking = matches!(stage, 0..=2 | 6);
        if !matches!(stage, 5 | 7) {
            let plan = UnitBuildPlan {
                breaking,
                position: ORIGIN,
                block: WALL,
                rotation: 0,
                config: vec![0],
            };
            assert!(matches!(
                work::advance(&world, &out, &worker, &plan, 0.5),
                work::Progress::Building
            ));
        }
        if tick == 0 {
            install(after);
        }
        simulate_logic(&world, &out, 1.);
        // The first update only accrues an instruction budget.
        if tick == 0 {
            continue;
        }
        for (index, pos) in [before, after].into_iter().enumerate() {
            let state = world.logic_executors.get(&pos).unwrap();
            let value = |name| &state.vars[state.program.var_index(name).unwrap()];
            let observed = value("demolishing").num() as i32;
            readings[index] += observed;
            trace.write_i(observed).unwrap();
            trace.write_f(value("fraction").num() as f32).unwrap();
            assert_eq!(value("output").objval, LObject::Block(WALL));
        }
    }
    fixture("site-motion.bin", &trace);
    assert_eq!(readings, [48, 0]);
}
