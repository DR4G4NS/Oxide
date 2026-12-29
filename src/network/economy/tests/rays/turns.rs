//! In a new grid either beam can still be disconnected when the diode
//! polls it. A later transfer can use both newly discovered links.
use super::*;
use crate::network::{
    buildings::{
        activity,
        base::{battery_status, read_battery},
    },
    economy::advance_grid,
    outbound::NOOP,
};

#[test]
fn beam_nodes_join_each_side_before_their_first_diode_transfer() {
    let mut trace = Vec::new();
    let mut totals = [0; 3];
    for a in [317, 318] {
        for b in [317, 318] {
            for (rotation, step) in DIR.into_iter().enumerate() {
                let back = CENTER - step * if a == 317 { 1 } else { 2 };
                let front = CENTER + step * if b == 317 { 1 } else { 2 };
                let anchors = [back, front, CENTER, back - 6 * step, front + 6 * step];
                let types = [a, b, 305, 306, 306];
                for order in [
                    [0, 1, 2],
                    [1, 0, 2],
                    [0, 2, 1],
                    [1, 2, 0],
                    [2, 0, 1],
                    [2, 1, 0],
                ] {
                    let w = erekir_test_world();
                    for i in [3, 4].into_iter().chain(order) {
                        let pos = anchors[i];
                        let id = types[i];
                        place(&w, pos, id, 1);
                        let facing = if i == 2 { rotation as u8 } else { 0 };
                        w.tiles.get_mut(&pos).unwrap().rotation = facing;
                        trace.write_b(i as u8).unwrap();
                        trace.write_i(pos).unwrap();
                        trace.write_s(id).unwrap();
                        trace.write_b(facing).unwrap();
                    }
                    rebuild_footprints(&w);
                    read_battery(&mut w.tiles.get_mut(&anchors[3]).unwrap(), 1.);
                    read_battery(&mut w.tiles.get_mut(&anchors[4]).unwrap(), 0.);
                    for tick in 0..16 {
                        *w.game_state.simulation_time.write() += 1.;
                        let power = advance_grid(&w, 1.);
                        activity::simulate_active_buildings(&w, &NOOP, 1., &power);
                        let source = battery_status(&w.tiles.get(&anchors[3]).unwrap());
                        let target = battery_status(&w.tiles.get(&anchors[4]).unwrap());
                        trace.write_f(source).unwrap();
                        trace.write_f(target).unwrap();
                        totals[0] += i32::from(tick == 0 && target > 0.);
                        totals[1] += i32::from(target > 0.);
                        for pos in [back, front] {
                            let beam = w.tiles.get(&pos).unwrap();
                            trace.write_b(beam.power_links.len() as u8).unwrap();
                            for &other in &beam.power_links {
                                trace.write_i(other).unwrap();
                            }
                            totals[2] += beam.power_links.len() as i32;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(totals, [32, 1472, 3072]);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("beam-turns.bin"), trace).unwrap();
    }
}
