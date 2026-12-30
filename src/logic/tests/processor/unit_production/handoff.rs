//! Follow consecutive passengers through a fractional completion. Dumping
//! a unit into the world and passing it into a receiver take different paths.
use super::*;
use crate::network::{
    codec::read_tcp_packet,
    economy::{building_center, initialize_received_unit_payload, unit_production_turn},
    wire::encode_block_snapshot,
};

#[test]
fn reconstructor_handoffs_preserve_partial_work_across_passengers() {
    let mut data = Vec::new();
    let mut observations = Vec::new();
    for block in (380..=383).chain(389..=392) {
        let kind = (0..70)
            .find(|&k| reconstructor_upgrade(block, k).is_some())
            .unwrap();
        for transfer in [false, true] {
            let result = run(&mut data, block, kind, transfer);
            observations.push((block, transfer, result));
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("upgrade-handoff.bin"), data).unwrap();
    }
    for (block, transfer, (empty, next)) in observations {
        let remainder = if transfer { 0.875 } else { 0. };
        assert_eq!(
            (empty, next),
            (remainder, remainder + 239.),
            "block={block}, transfer={transfer}"
        );
    }
}

fn run(data: &mut Vec<u8>, block: i16, kind: i16, transfer: bool) -> (f32, f32) {
    let mut w = logic_test_world("upgrade handoff");
    w.floors.fill(33);
    w.wave_rules.write().unit_cap = 20;
    let size = |id| i32::from(crate::game::content::block_size(id));
    let output = CELL + ((size(block) / 2 + (size(417) + 1) / 2) << 16);
    data.write_s(block).unwrap();
    data.write_s(kind).unwrap();
    data.write_i(if transfer { output } else { -1 }).unwrap();
    for (pos, id) in [(CELL, block), (output, 417)] {
        if pos == output && !transfer {
            continue;
        }
        let occupied = block_footprint(&w, pos, id).unwrap();
        for &cell in &occupied {
            assert!(w.tile_footprint.insert(cell, pos).is_none());
        }
        w.tiles.insert(
            pos,
            DynamicTile {
                position: pos,
                occupied,
                team: 1,
                block: id,
                generation: pos as u64,
                config: vec![0],
                ..Default::default()
            },
        );
        after_placement(&w, pos, &[0]);
    }

    let recipe = reconstructor_recipe(block).unwrap();
    let progress = recipe.build_time - 0.625;
    let supply = recipe.liquid_rate * 360.;
    data.write_f(progress).unwrap();
    data.write_s(recipe.liquid_id).unwrap();
    data.write_f(supply).unwrap();
    data.write_i(recipe.items.len() as i32).unwrap();
    for &(id, amount) in recipe.items {
        data.write_s(id).unwrap();
        data.write_i(2 * amount).unwrap();
    }
    {
        let mut b = w.tiles.get_mut(&CELL).unwrap();
        b.inventory = recipe.items.iter().map(|&(id, n)| (id, 2 * n)).collect();
        if recipe.liquid_id >= 0 {
            set_crafter_liquid(&mut b, recipe.liquid_id, supply);
        }
    }
    // Observed departure step and entry offset at a 2.5-tick delta.
    // A ground unit can stay inside the source for one more update
    // while its body still overlaps the building.
    let (departure, entry) = match block {
        380 | 389 => (if transfer { 9 } else { 10 }, -21.5),
        381 | 392 => (14, -20.75),
        382 => (if transfer { 18 } else { 19 }, -21.75),
        383 => (23, -21.),
        390 | 391 => (9, -21.5),
        _ => unreachable!(),
    };
    let mut first = 0.;
    let power = HashMap::from([(CELL, 1.)]);
    let (x, y) = building_center(CELL, block);
    for step in 1..=420 {
        if step == 1 || step == 181 {
            let mut passenger = passenger_body(&w, kind, 1, 4200 + step, 0.).unwrap();
            (passenger.x, passenger.y) = (x, y);
            let mut b = w.tiles.get_mut(&CELL).unwrap();
            assert!(
                b.payload.is_none(),
                "block={block} transfer={transfer} step={step}"
            );
            b.payload = Some(Box::new(CarriedPayload::Unit(passenger)));
            initialize_received_unit_payload(&mut b, x, y, 0.);
            if step == 1 {
                b.production_progress = progress;
            }
        }
        let dt = if (2..=100).contains(&step) { 2.5 } else { 1. };
        data.write_f(dt).unwrap();
        w.game_state.simulation_time.advance(dt);
        let body = w.tiles.get(&CELL).unwrap().clone();
        unit_production_turn(&w, &NOOP, body, dt, 1.);
        let t = w.tiles.get(&CELL).unwrap().clone();
        data.write_f(t.production_progress).unwrap();
        let held = match t.payload.as_deref() {
            Some(CarriedPayload::Unit(u)) => u.unit_type,
            _ => -1,
        };
        if step < 181 {
            assert_eq!(
                held == -1,
                step >= departure,
                "block={block} transfer={transfer} step={step}"
            );
        }
        data.write_s(held).unwrap();
        if step == 180 {
            assert_eq!(held, -1);
            assert_eq!(
                w.tiles.get(&output).is_some_and(|t| t.payload.is_some()),
                transfer
            );
            if transfer {
                let receiver = w.tiles.get(&output).unwrap();
                let offset = crate::network::economy::unit_block_pay_vector(&receiver);
                assert_eq!(offset, (entry, 0.), "block={block}");
                data.write_f(offset.0).unwrap();
                data.write_f(offset.1).unwrap();
            }
            first = t.production_progress;
        }
        if matches!(step, 1 | 180 | 181 | 360 | 420) {
            let packet = encode_block_snapshot(&w, &t, &power).unwrap().unwrap();
            let bytes = read_tcp_packet(packet.as_slice()).unwrap();
            data.write_i(i32::try_from(bytes.len() - 11).unwrap())
                .unwrap();
            data.extend_from_slice(&bytes[11..]);
            w.tiles.insert(
                CELL,
                serde_json::from_slice(&serde_json::to_vec(&t).unwrap()).unwrap(),
            );
        }
    }
    let last = w.tiles.get(&CELL).unwrap().production_progress;
    (first, last)
}
