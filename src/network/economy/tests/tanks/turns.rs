//! A single wet inlet can wake an entire row of sleeping conduits.
use super::*;
use crate::network::{outbound::NOOP, simulation::frame};

const DELTA: [f32; 8] = [0.25, 0.5, 1.5, 0.25, 2.25, 0.75, 1., 1.5];
const ORDERS: [[usize; 5]; 3] = [[0, 1, 2, 3, 4], [4, 3, 2, 1, 0], [1, 3, 0, 4, 2]];

fn trace(bytes: &mut Vec<u8>, pipe: i16, order: usize, varying: bool) -> [i32; 3] {
    let world = erekir_test_world();
    world.wave_rules.write().can_game_over = false;
    let mut sites = [CENTER; 5];
    let mut ages = [0; 5];
    let mut totals = [0; 3];
    let direction = if order == 2 { 2 } else { 0 };
    let stride = if direction == 0 { 1 << 16 } else { -(1 << 16) };
    bytes.write_s(pipe).unwrap();
    bytes.write_b(direction).unwrap();
    for &i in &ORDERS[order] {
        let at = CENTER + i as i32 * stride;
        let block = match i {
            0 => 414,
            4 => 289,
            _ => pipe,
        };
        sites[i] = at;
        ages[i] = place(&world, at, block, direction, 1).generation;
        bytes.write_b(i as u8).unwrap();
        bytes.write_i(at).unwrap();
    }
    world.tiles.get_mut(&sites[4]).unwrap().enabled = false;
    let mut dormant = [false; 5];
    for tick in 0..480 {
        let delta = if varying {
            DELTA[tick % DELTA.len()]
        } else {
            1.
        };
        let on = (order == 2 || tick >= 81) && !(253..325).contains(&tick);
        let enable = !(174..211).contains(&tick);
        let drain = tick % 29 == 0 || (253..325).contains(&tick);
        world.tiles.get_mut(&sites[0]).unwrap().config =
            if on { vec![5, 4, 0, 0] } else { vec![0] };
        world.tiles.get_mut(&sites[2]).unwrap().enabled = enable;
        if drain {
            set_liquid(&mut world.tiles.get_mut(&sites[4]).unwrap(), 0, 0.);
        }
        bytes.write_f(delta).unwrap();
        bytes.write_bool(on).unwrap();
        bytes.write_bool(enable).unwrap();
        bytes.write_bool(drain).unwrap();
        world.game_state.simulation_time.advance(delta);
        frame::update(&world, &NOOP, delta);
        for (i, &at) in sites.iter().enumerate() {
            let active = world.game_state.extras.buildings.lock().slot(at, ages[i]);
            let volume = stored_liquid_amount(&world.tiles.get(&at).unwrap(), 0);
            bytes
                .write_i(active.map_or(-1, |slot| slot as i32))
                .unwrap();
            bytes.write_f(volume).unwrap();
            totals[0] += i32::from(active.is_none());
            totals[1] += i32::from(dormant[i] && active.is_some());
            totals[2] += i32::from(i == 4 && volume > 0.);
            dormant[i] = active.is_none();
        }
        if (tick + 1) % 120 == 0 {
            let tile = world.tiles.get(&sites[4]).unwrap().clone();
            let frame = encode_block_snapshot(&world, &tile, &HashMap::new())
                .unwrap()
                .unwrap();
            let packet = read_tcp_packet(frame.as_slice()).unwrap();
            let body = &packet[11..];
            bytes.write_us(body.len() as u16).unwrap();
            bytes.extend_from_slice(body);
        }
    }
    totals
}

#[test]
fn conduit_lines_follow_live_building_turns_fractional_time_and_wakes() {
    let mut bytes = Vec::new();
    let mut totals = [0; 3];
    for pipe in [286, 287, 288, 296] {
        for order in 0..ORDERS.len() {
            for varying in [false, true] {
                let result = trace(&mut bytes, pipe, order, varying);
                for i in 0..3 {
                    totals[i] += result[i];
                }
            }
        }
    }
    assert_eq!(totals, [1668, 120, 8260]);
    record("liquid-turns.bin", &bytes);
}

#[test]
fn conduit_json_keeps_the_interval_but_native_sync_omits_it() {
    use crate::engine::save_io::write_msav_building_chunk_for_version;
    let w = erekir_test_world();
    let receiver = CENTER + (1 << 16);
    place(&w, CENTER, 286, 0, 1);
    place(&w, receiver, 289, 0, 1);
    w.tiles.get_mut(&receiver).unwrap().enabled = false;
    let volume = || stored_liquid_amount(&w.tiles.get(&receiver).unwrap(), 0);
    let stock = || set_liquid(&mut w.tiles.get_mut(&CENTER).unwrap(), 0, 10.);
    stock();
    simulate_liquids(&w, &NOOP, 1., &HashMap::new());
    assert_eq!(volume(), 10.);
    stock();
    simulate_liquids(&w, &NOOP, 0.5, &HashMap::new());
    let source = w.tiles.get(&CENTER).unwrap().clone();
    assert_eq!(source.production_progress, 1.);
    let resumed: DynamicTile =
        serde_json::from_slice(&serde_json::to_vec(&source).unwrap()).unwrap();
    let mut native = resumed.clone();
    native.production_progress = 0.;
    assert_eq!(
        write_msav_building_chunk_for_version(&native, 13).unwrap(),
        write_msav_building_chunk_for_version(&resumed, 13).unwrap()
    );
    w.tiles.insert(CENTER, resumed);
    simulate_liquids(&w, &NOOP, 0.25, &HashMap::new());
    assert_eq!(volume(), 10.);
    simulate_liquids(&w, &NOOP, 0.25, &HashMap::new());
    let moved = volume();
    assert!(moved > 10.);
    stock();
    // A backwards clock is immediately eligible, as in Arc.Interval.
    *w.game_state.simulation_time.write() = 0.;
    simulate_liquids(&w, &NOOP, 0.25, &HashMap::new());
    assert!(volume() > moved);
}

fn bridge_pressure(bytes: &mut Vec<u8>, rotation: u8, block: i16, linked: bool) -> usize {
    let world = erekir_test_world();
    world.wave_rules.write().can_game_over = false;
    let step = [1 << 16, 1, -(1 << 16), -1][rotation as usize];
    let receiver = CENTER + if linked { 4 } else { 1 } * step;
    let target = if linked { 298 } else { 299 };
    place(&world, CENTER, block, rotation, 1);
    place(&world, receiver, target, rotation, 1);
    world.tiles.get_mut(&receiver).unwrap().enabled = false;
    bytes.write_b(rotation).unwrap();
    bytes.write_i(CENTER).unwrap();
    bytes.write_i(receiver).unwrap();
    bytes.write_s(block).unwrap();
    bytes.write_s(target).unwrap();

    let mut fed = 0;
    for tick in 0..480 {
        let delta = DELTA[tick % DELTA.len()];
        // The last two values from sector 76 round upward in a bridge dump.
        let amount = [6., 0.00005, 0.0001, 0.00011, 0.122977905, 0., 1.7949288][tick % 7];
        set_liquid(&mut world.tiles.get_mut(&CENTER).unwrap(), 0, amount);
        set_liquid(&mut world.tiles.get_mut(&receiver).unwrap(), 0, 0.);
        bytes.write_f(delta).unwrap();
        bytes.write_f(amount).unwrap();
        world.game_state.simulation_time.advance(delta);
        frame::update(&world, &NOOP, delta);
        let left = stored_liquid_amount(&world.tiles.get(&CENTER).unwrap(), 0);
        let moved = stored_liquid_amount(&world.tiles.get(&receiver).unwrap(), 0);
        bytes.write_f(left).unwrap();
        bytes.write_f(moved).unwrap();
        fed += usize::from(moved > 0.);
        if block != 298 && amount > 0.0001 {
            assert_eq!(moved, amount / 100. * 100.);
            assert_eq!(left, (amount - moved).max(0.));
        }
        if tick % 120 == 119 {
            let tile = world.tiles.get(&CENTER).unwrap().clone();
            let frame = encode_block_snapshot(&world, &tile, &HashMap::new())
                .unwrap()
                .unwrap();
            let packet = read_tcp_packet(frame.as_slice()).unwrap();
            let body = &packet[11..];
            bytes.write_us(u16::try_from(body.len()).unwrap()).unwrap();
            bytes.extend_from_slice(body);
        }
    }
    fed
}

#[test]
fn liquid_bridges_time_unlinked_steps_and_credit_the_rounded_offer() {
    let mut bytes = Vec::new();
    let mut moved = Vec::new();
    for rotation in 0..4 {
        for (block, linked) in [(298, false), (298, true), (293, false), (294, false)] {
            moved.push(bridge_pressure(&mut bytes, rotation, block, linked));
        }
    }
    record("liquid-forward.bin", &bytes);
    assert_eq!(moved, [198, 412, 274, 274].repeat(4));
}
