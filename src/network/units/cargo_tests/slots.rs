//! EntityGroup swaps the final entry into a vacated slot while iterating.
use super::*;
use crate::network::simulation::simulate_allied_units;

fn record(out: &mut Vec<u8>, u: &EnemyUnit) {
    for v in [u.x, u.y, u.velocity_x, u.velocity_y, u.rotation] {
        out.write_f(v).unwrap();
    }
}

#[test]
fn boarding_swaps_live_turns_and_unloading_adds_a_passenger_to_this_tick() {
    let mut out = vec![];
    for kind in [22, 23, 24, 52, 54] {
        for slots in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [2, 0, 1],
            [1, 2, 0],
            [2, 1, 0],
        ] {
            let mut w = authority_world();
            w.floors.fill(33);
            let mut ids = [0; 3];
            out.write_s(kind).unwrap();
            for slot in slots {
                let (ty, x, y, angle, v) = match slot {
                    0 => (kind, 80., 160., 22., 0.5),
                    1 => (0, 82., 160., 0., 0.25),
                    _ => (0, 213., 211., 0., 0.75),
                };
                let id = spawn_unit_world(&w, ty, 1, x, y, angle).unwrap();
                w.enemies.get_mut(&id).unwrap().velocity_x = v;
                ids[slot] = id;
                out.write_b(slot as u8).unwrap();
                out.write_i(id).unwrap();
            }
            for tick in 1..=8 {
                if matches!(tick, 1 | 4) {
                    let mut o = fresh_command_order(ids[0], if tick == 1 { 6 } else { 8 });
                    if tick == 1 {
                        o.target_x = Some(231.);
                        o.target_y = Some(174.);
                    }
                    w.unit_orders.insert(ids[0], o);
                }
                *w.game_state.simulation_time.write() = 1000. + tick as f32;
                w.game_state
                    .world_ticks
                    .store(tick as u64, Ordering::Relaxed);
                w.game_state.extras.destruction.lock().rand =
                    crate::engine::arc_rand::ArcRand::new(911 + tick);
                collision::sample_motion(&w, 1.);
                simulate_allied_units(&w, &NOOP, 1.);
                let live = w.active_unit_ids();
                assert_eq!(live.len(), if tick < 4 { 2 } else { 3 });
                out.write_b(live.len() as u8).unwrap();
                for id in live {
                    out.write_b(if id == ids[0] {
                        0
                    } else if id == ids[2] {
                        2
                    } else {
                        1
                    })
                    .unwrap();
                    record(&mut out, &w.enemies.get(&id).unwrap());
                }
                let u = w.enemies.get(&ids[0]).unwrap();
                assert_eq!(u.payloads.len(), usize::from(tick < 4));
                out.write_b(u.payloads.len() as u8).unwrap();
                for item in &u.payloads {
                    let CarriedPayload::Unit(p) = item else {
                        panic!("unexpected building")
                    };
                    record(&mut out, p);
                }
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("boarding-order.bin"), out).unwrap();
    }
}
