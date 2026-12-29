//! The same last wall reaches each plan either directly or through
//! its basic assembly module. The building order determines whether
//! the assembler can consume it yet when the processor reads progress.
use super::*;
use crate::network::{
    buildings::{
        activity, base, block_footprint, payload_production::fresh_build,
        placement::after_placement,
    },
    economy::{assembler_plan, assembly, inventory_count, stored_liquid_amount},
    outbound::NOOP,
    world::{DynamicWorld, EnemyUnit},
};
use std::collections::HashMap;

const POS: [i32; 3] = [6 << 16 | 15, 24 << 16 | 15, 15 << 16 | 28];
const PROGRAM: &str = "getblock building plant 6 15
getblock building module 24 15
sensor made plant @progress
sensor running plant @efficiency
sensor coolant plant @cyanogen
sensor stock plant @payloadCount
sensor waiting module @payloadCount
sensor active module @efficiency
end";

fn place(world: &DynamicWorld, position: i32, block: i16, n: usize) {
    let occupied = block_footprint(world, position, block).unwrap();
    for &cell in &occupied {
        assert!(world.tile_footprint.insert(cell, position).is_none());
    }
    let config = if block == 443 {
        config(PROGRAM, &[])
    } else {
        vec![0]
    };
    let t = DynamicTile {
        position,
        block,
        team: 1,
        generation: n as u64 + 1,
        occupied,
        config: config.clone(),
        rotation: if block == 396 { 2 } else { 0 },
        health: crate::game::content::block_health(block),
        ..Default::default()
    };
    world.tiles.insert(position, t);
    after_placement(world, position, &config);
}

fn formation(world: &DynamicWorld) {
    use crate::state::game_state::AssemblerDroneBind;
    let mut bind = AssemblerDroneBind::default();
    for (index, (x, y)) in [(172., 172.), (68., 172.), (68., 68.), (172., 68.)]
        .into_iter()
        .enumerate()
    {
        let id = 700 + index as i32;
        let u = EnemyUnit {
            id,
            team: 1,
            x,
            y,
            unit_type: 63,
            health: 100.,
            rotation: 225. + 90. * index as f32,
            entity_class: crate::game::unit_types::unit_stats(63)
                .unwrap()
                .entity_class,
            elevation: 1.,
            status_effect: -1,
            ..Default::default()
        };
        bind.unit_ids.push(id);
        world.enemies.insert(id, u);
        world.register_unit_group(id);
    }
    world
        .game_state
        .extras
        .assembler_drones
        .lock()
        .insert(POS[0], bind);
}

#[test]
fn assembly_consumption_tracks_module_arrivals_and_processor_order() {
    let mut trace = Vec::new();
    trace.write_utf(PROGRAM).unwrap();
    let mut counts = [0; 4];
    for block in 393..=395 {
        for tier in 0..=1 {
            for order in [
                [0, 1, 2],
                [1, 0, 2],
                [0, 2, 1],
                [1, 2, 0],
                [2, 1, 0],
                [2, 0, 1],
            ] {
                let world = logic_test_world("assembly turns");
                world.wave_rules.write().unit_cap = 50;
                trace.write_s(block).unwrap();
                trace.write_b(tier as u8).unwrap();
                for (n, i) in order.into_iter().enumerate() {
                    let kind = [block, if tier == 1 { 396 } else { 346 }, 443][i];
                    trace.write_b(i as u8).unwrap();
                    place(&world, POS[i], kind, n);
                }
                formation(&world);
                let (_, _, requirements) = assembler_plan(block, tier).unwrap();
                let (wall, needed) = requirements[1];
                {
                    let mut plant = world.tiles.get_mut(&POS[0]).unwrap();
                    plant.payload_inventory = vec![requirements[0], (wall, needed - 1)];
                    base::set_liquid(&mut plant, 10, 40.);
                }
                *world.game_state.simulation_time.write() = 240.;
                for tick in 0..144 {
                    let dt = [1., 0.75, 1.5, 2., 0.5][tick % 5];
                    *world.game_state.simulation_time.write() += dt;
                    trace.write_f(dt).unwrap();
                    let mut power = HashMap::new();
                    for (i, &key) in POS[..=tier].iter().enumerate() {
                        let energy = if i == 1 && tick < 24 {
                            0.
                        } else if i == 1 {
                            1.
                        } else {
                            [1., 0.75, 0., 0.375][(tick / 17 + i) % 4]
                        };
                        power.insert(key, energy);
                        let mut t = world.tiles.get_mut(&key).unwrap();
                        t.enabled = !(78..92).contains(&tick);
                        if tick == 45 {
                            t.modifiers.apply_slowdown(0.625, 19.);
                        }
                        trace.write_f(energy).unwrap();
                        trace.write_bool(t.enabled).unwrap();
                    }
                    if tick == 17 {
                        let payload = fresh_build(&world, 1, wall).unwrap();
                        world.tiles.get_mut(&POS[tier]).unwrap().payload = Some(Box::new(payload));
                    }
                    world
                        .game_state
                        .extras
                        .destruction
                        .lock()
                        .rand
                        .set_seed(9854 + tick as i64);
                    crate::network::economy::simulate_repair_and_cargo(&world, &NOOP, dt, &power);
                    activity::simulate_active_buildings(&world, &NOOP, dt, &power);
                    {
                        let state = world.logic_executors.get(&POS[2]).unwrap();
                        for name in ["made", "running", "coolant", "stock", "waiting", "active"] {
                            trace.write_f(var_num(&state, name) as f32).unwrap();
                        }
                        counts[0] += i32::from(var_num(&state, "running") > 0.);
                        counts[1] += i32::from(var_num(&state, "waiting") > 0.);
                    }
                    let t = world.tiles.get(&POS[0]).unwrap().clone();
                    trace.write_f(assembly::sample(&t)).unwrap();
                    trace.write_f(assembly::progress(&world, &t)).unwrap();
                    trace.write_f(stored_liquid_amount(&t, 10)).unwrap();
                    trace.write_bool(t.modifiers.power_ready.unwrap()).unwrap();
                    let n = inventory_count(&t.payload_inventory, wall);
                    trace.write_i(n).unwrap();
                    counts[2] += i32::from(n == needed);
                    counts[3] += i32::from(assembly::progress(&world, &t) > 0.);
                    trace
                        .write_f(world.game_state.extras.destruction.lock().rand.next_float())
                        .unwrap();
                }
            }
        }
    }
    assert_eq!(counts, [2673, 144, 4446, 4419]);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("assembly-turns.bin"), trace).unwrap();
    }
}
