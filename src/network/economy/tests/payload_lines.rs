use super::{ducts::record, erekir_test_world, erekir_tile};
use crate::{
    game::content::block_health,
    network::{
        buildings::{block_footprint, payload_conveyor},
        codec::Writes,
        outbound::NOOP,
        simulation::simulate_payload_conveyors,
        world::{CarriedBuildPayload, CarriedPayload},
    },
};
fn pos(x: i32, y: i32) -> i32 {
    (x << 16) | y
}

fn run(data: &mut Vec<u8>, case: i32) -> usize {
    let world = erekir_test_world();
    let b = if case % 2 == 0 { 398 } else { 400 };
    let mut line = match case {
        0 | 1 => vec![
            (8, 11, b, 0),
            (11, 11, b, 0),
            (14, 11, b, 1),
            (14, 14, b, 1),
            (14, 17, b, 0),
            (17, 17, b, 0),
        ],
        2 | 3 => vec![
            (8, 11, b, 0),
            (11, 11, b + 1, 0),
            (14, 11, b, 0),
            (11, 14, b, 1),
            (11, 8, b, 3),
        ],
        4 | 5 => vec![(8, 11, b, 0), (11, 11, b, 1), (11, 14, b, 2), (8, 14, b, 3)],
        _ => vec![
            (8, 11, 398, 0),
            (11, 11, 401, 0),
            (14, 11, 398, 0),
            (11, 14, 400, 1),
            (11, 8, 400, 3),
        ],
    };
    if case % 2 == 1 {
        line.reverse();
    }
    data.write_b(line.len() as u8).unwrap();
    for (n, &(x, y, id, rotation)) in line.iter().enumerate() {
        let key = pos(x, y);
        let mut t = erekir_tile(key, id, rotation);
        t.generation = 1 + n as u64;
        t.occupied = block_footprint(&world, key, id).unwrap();
        if id == 399 || id == 401 {
            t.config = vec![5, 1, 0, 216];
        }
        world.tiles.insert(key, t);
        data.write_i(key).unwrap();
        data.write_s(id).unwrap();
        data.write_b(rotation).unwrap();
    }
    let mut supplied = 0;
    let mut delivered = 0;
    let mut clock = 240.;
    for tick in 1..=1440 {
        let delta = if case % 2 == 1 {
            [0.5, 1., 1.25, 1.5, 2.][tick as usize % 5]
        } else {
            1.
        };
        clock += delta;
        *world.game_state.simulation_time.write() = clock;
        data.write_f(delta).unwrap();
        for (i, &(x, y, id, _)) in line.iter().enumerate() {
            let mut t = world.tiles.get_mut(&pos(x, y)).unwrap();
            let port = match case {
                0 | 1 => x == 17,
                4 | 5 => x == 8 && y == 14 && tick > 480,
                _ => x == 14 || y == 14 || y == 8,
            };
            let removed = port && (tick + 31 * i as i32) % 73 == 0 && t.payload.take().is_some();
            delivered += usize::from(removed);
            t.enabled = case == 0 || (tick + 25 * i as i32) % 221 >= 30;
            let cargo = if x == 8 && y == 11 && (tick == 1 || tick % 19 == 0) && t.payload.is_none()
            {
                let wall = if supplied % 2 == 0 { 216 } else { 218 };
                let mut stone = erekir_tile(0, wall, 0);
                stone.health = block_health(wall);
                t.payload = Some(Box::new(CarriedPayload::Build(CarriedBuildPayload {
                    tile: stone,
                    version: 0,
                    sync: Vec::new(),
                })));
                payload_conveyor::receive(&mut t, None, clock);
                supplied += 1;
                wall
            } else {
                -1
            };
            data.write_bool(t.enabled).unwrap();
            data.write_bool(removed).unwrap();
            data.write_s(cargo).unwrap();
            assert_eq!(id, t.block);
        }
        simulate_payload_conveyors(&world, &NOOP, delta);
        let mut held = 0;
        for &(x, y, _, _) in &line {
            let key = pos(x, y);
            let t = world.tiles.get(&key).unwrap().clone();
            held += usize::from(t.payload.is_some());
            let (step, accepted, animation, last, current) = payload_conveyor::clocks(&t);
            data.write_i(step).unwrap();
            data.write_i(accepted).unwrap();
            data.write_f(animation).unwrap();
            data.write_f(last).unwrap();
            data.write_f(current).unwrap();
            record(data, &world, key, tick);
            if tick % 157 == 0 {
                let json = serde_json::to_vec(&t).unwrap();
                world
                    .tiles
                    .insert(key, serde_json::from_slice(&json).unwrap());
            }
        }
        assert_eq!(delivered + held, supplied);
    }
    assert!(delivered > 0, "case {case}");
    delivered
}
#[test]
fn payload_lines_follow_global_clock_through_turns_loops_and_sorted_splits() {
    let mut data = vec![];
    let deliveries: usize = (0..8).map(|i| run(&mut data, i)).sum();
    assert!(deliveries > 20);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("payload-lines.bin"), data).unwrap();
    }
}
