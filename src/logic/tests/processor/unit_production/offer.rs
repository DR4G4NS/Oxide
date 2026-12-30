//! A busy unit block still gets a tile update before a conveyor tests
//! acceptance. Sector 55 has a crawler queued behind an active upgrade.
use super::*;
use crate::{game::content::block_size, network::economy::unit_block_pay_vector};

#[test]
fn queued_payloads_advance_the_receiving_unit_block_before_acceptance() {
    let mut trace = Vec::new();
    let mut cases = 0;
    for (block, input) in [
        (380, 10),
        (381, 11),
        (382, 12),
        (383, 13),
        (377, -1),
        (386, -1),
        (389, 38),
        (392, 44),
    ] {
        for first in [true, false] {
            for loaded in [true, false] {
                run(&mut trace, block, input, first, loaded);
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 32);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("queued-unit.bin"), trace).unwrap();
    }
}

fn run(trace: &mut Vec<u8>, block: i16, input: i16, first: bool, loaded: bool) {
    let world = logic_test_world("unit production behind payloads");
    {
        let mut rules = world.wave_rules.write();
        rules.unit_cap = 8;
        rules.unit_factory_activation_delay = 100.;
        rules
            .team_rules
            .entry(1)
            .or_default()
            .unit_factory_activation_delay = 50.;
    }
    let offset = (i32::from(block_size(block)) - 1) / 2 + 2;
    let lane = CELL - (offset << 16);
    let mut sites = [(lane, 398, 0), (CELL, block, 3)];
    if !first {
        sites.reverse();
    }
    let choice = if input < 0 {
        factory_plan_config(0)
    } else {
        vec![0]
    };
    let (items, liquid, supply) = if input < 0 {
        let plan = unit_factory_recipe(block, &choice).unwrap();
        (plan.requirements, -1, 0.)
    } else {
        let recipe = reconstructor_recipe(block).unwrap();
        (recipe.items, recipe.liquid_id, recipe.liquid_rate * 112.25)
    };
    trace.write_s(block).unwrap();
    trace.write_s(input).unwrap();
    trace.write_bool(loaded).unwrap();
    for (n, (pos, id, rotation)) in sites.into_iter().enumerate() {
        let occupied = block_footprint(&world, pos, id).unwrap();
        for &cell in &occupied {
            assert!(world.tile_footprint.insert(cell, pos).is_none());
        }
        let config = if pos == CELL { choice.clone() } else { vec![0] };
        world.tiles.insert(
            pos,
            DynamicTile {
                position: pos,
                occupied,
                block: id,
                team: 1,
                rotation,
                generation: n as u64 + 1,
                config: config.clone(),
                ..Default::default()
            },
        );
        after_placement(&world, pos, &config);
        trace.write_i(pos).unwrap();
        trace.write_s(id).unwrap();
        trace.write_b(rotation).unwrap();
    }
    let passenger = |kind, id, x| {
        let mut u = passenger_body(&world, kind, 1, id, 0.).unwrap();
        u.x = x;
        u.y = 112.;
        Some(Box::new(CarriedPayload::Unit(u)))
    };
    if loaded {
        let cargo = passenger(10, 36, (14 - offset) as f32 * 8.);
        world.tiles.get_mut(&lane).unwrap().payload = cargo;
    }

    let start = if block == 380 { 195.598 } else { 0. };
    let holding = if input >= 0 {
        passenger(input, 37, 112.)
    } else {
        None
    };
    {
        let mut t = world.tiles.get_mut(&CELL).unwrap();
        t.production_progress = start;
        t.payload = holding;
        if liquid >= 0 {
            set_crafter_liquid(&mut t, liquid, supply);
        }
        t.inventory = items.iter().map(|&(id, amount)| (id, 2 * amount)).collect();
    }
    trace.write_f(start).unwrap();
    trace.write_s(liquid).unwrap();
    trace.write_f(supply).unwrap();
    trace.write_i(items.len() as i32).unwrap();
    for &(id, amount) in items {
        trace.write_s(id).unwrap();
        trace.write_i(2 * amount).unwrap();
    }
    // Interval time can be ahead after a rotation or behind after a
    // native resume or a long frame. Probe both sides of the float tie.
    let clock = &world.game_state.simulation_time;
    let machine = world.tiles.get(&CELL).unwrap().clone();
    for (tick, timers) in [
        (0., 4600.),
        (149.999999, 700.),
        (150., 0.),
        (151., 1.),
        (146., 12.),
        (150., 0.),
    ] {
        clock.restore(crate::state::clock::ClockValue { tick, timers });
        if tick == 146. {
            assert_eq!(clock.advance(8.), 4.);
        }
        let elapsed = clock.tick();
        let active = world.wave_rules.read().activate_unit_factories(1, elapsed);
        assert_eq!(active, elapsed >= 150.);
        let request = crate::network::economy::unit_power_request(&world, &machine);
        if input < 0 {
            assert_eq!(request, active);
            let ready = crate::network::economy::unit_block_consumption_ready(
                Some(&world),
                &machine,
                &world.wave_rules.read(),
                elapsed,
            );
            assert_eq!(ready, active);
            let role = crate::network::economy::effective_power_role(&world, &machine, 1.).unwrap();
            assert_eq!(role.demand > 0., active);
        }
        trace.write_d(elapsed).unwrap();
        trace.write_f(*clock.read()).unwrap();
        trace.write_bool(active).unwrap();
        trace.write_bool(request).unwrap();
    }
    let mut completed = None;
    let mut released = None;
    for step in 1..=420 {
        // Supply changes exactly on a handoff. The cached efficiency
        // differs on either side of the normal building turn.
        let power = if block == 380 {
            1.
        } else {
            match step % 90 {
                0 => 0.,
                44 | 89 => 0.25,
                45 => 0.75,
                _ => 1.,
            }
        };
        trace.write_f(power).unwrap();
        world.tiles.get_mut(&CELL).unwrap().power_stored = power;
        world.game_state.simulation_time.advance(1.);
        activity::simulate_active_buildings(&world, &NOOP, 1., &HashMap::from([(CELL, power)]));
        let t = world.tiles.get(&CELL).unwrap();
        let kind = match t.payload.as_deref() {
            Some(CarriedPayload::Unit(u)) => u.unit_type,
            _ => -1,
        };
        if block == 380 && completed.is_none() && kind == 11 {
            completed = Some(step);
        }
        if block == 380 && released.is_none() && kind < 0 {
            released = Some(step);
        }
        trace.write_f(t.production_progress).unwrap();
        trace.write_f(stored_liquid_amount(&t, liquid)).unwrap();
        trace
            .write_f(t.modifiers.base_efficiency.unwrap_or_default())
            .unwrap();
        trace.write_i(inventory_total(&t.inventory)).unwrap();
        trace.write_s(kind).unwrap();
        if kind >= 0 {
            let (x, y) = unit_block_pay_vector(&t);
            trace.write_f(x).unwrap();
            trace.write_f(y).unwrap();
        }
        drop(t);
        trace
            .write_bool(world.tiles.get(&lane).unwrap().payload.is_some())
            .unwrap();
    }
    if block == 380 {
        assert_eq!(completed, Some(if loaded { 398 } else { 406 }));
        assert_eq!(released, loaded.then_some(415));
    }
}
