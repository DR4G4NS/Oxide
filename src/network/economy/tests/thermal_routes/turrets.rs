//! A turret samples its heat links between ordinary building turns.
//! Its efficiency is based on the previous sample, even when a heater
//! changes power during the current frame.
use super::*;
use crate::network::{
    buildings::{activity::simulate_active_buildings, placement::after_placement},
    outbound::NOOP,
};

fn layout(n: usize) -> [usize; 4] {
    let mut rank = n;
    let mut order = [0, 1, 2, 3];
    for i in (1..4).rev() {
        order.swap(i, rank % (i + 1));
        rank /= i + 1;
    }
    order
}

#[test]
fn heat_turrets_sample_the_previous_output_and_trigger_the_first_relay_visit() {
    let mut trace = Vec::new();
    let mut totals = [0; 4];
    for block in [372, 376] {
        for fast in [false, true] {
            for permutation in 0..24 {
                let mut w = erekir_test_world();
                w.core_position = (39 << 16) | 39;
                *w.game_state.core_health.write() = 0.;
                let sites = [
                    if fast {
                        Site(418, 7, 15, 0)
                    } else {
                        Site(203, 6, 15, 0)
                    },
                    Site(207, 8, 15, 0),
                    Site(206, 11, 15, 0),
                    Site(block, if block == 372 { 14 } else { 15 }, 15, 0),
                ];
                for (i, index) in layout(permutation).into_iter().enumerate() {
                    let s = sites[index];
                    let mut t = erekir_tile(s.key(), s.0, s.3);
                    t.health = crate::game::content::block_health(t.block);
                    t.generation = i as u64 + 1;
                    t.occupied = block_footprint(&w, t.position, t.block).unwrap();
                    for &p in &t.occupied {
                        assert!(w.tile_footprint.insert(p, t.position).is_none());
                    }
                    w.tiles.insert(s.key(), t);
                    after_placement(&w, s.key(), &[]);
                    trace.write_b(index as u8).unwrap();
                    trace.write_s(s.0).unwrap();
                    trace.write_i(s.key()).unwrap();
                }
                for tick in 0..192 {
                    let dt = if permutation % 2 == 0 {
                        1.
                    } else {
                        [1., 0.25, 1.75, 0.5][tick % 4]
                    };
                    w.game_state.simulation_time.advance(dt);
                    let heater = if (32..=53).contains(&(tick % 75)) {
                        0.375
                    } else {
                        1.
                    };
                    let turret = if (21..=35).contains(&(tick % 81)) {
                        0.5
                    } else {
                        1.
                    };
                    let switches = [
                        tick % 17 < 9,
                        !(70..93).contains(&tick),
                        !(132..147).contains(&tick),
                        !(98..115).contains(&tick),
                    ];
                    trace.write_f(dt).unwrap();
                    trace.write_f(heater).unwrap();
                    trace.write_f(turret).unwrap();
                    for (s, on) in sites.iter().zip(switches) {
                        w.tiles.get_mut(&s.key()).unwrap().enabled = on;
                        trace.write_bool(on).unwrap();
                    }
                    let power = HashMap::from([(sites[0].key(), heater), (sites[3].key(), turret)]);
                    simulate_active_buildings(&w, &NOOP, dt, &power);
                    for s in &sites[..3] {
                        trace
                            .write_f(heat::sense(&w.tiles.get(&s.key()).unwrap()))
                            .unwrap();
                    }
                    let t = w.tiles.get(&sites[3].key()).unwrap();
                    let c = &t.turret.as_ref().unwrap().control;
                    for value in [c.heat, c.efficiency, c.potential, t.production_progress] {
                        trace.write_f(value).unwrap();
                    }
                    totals[0] += 1;
                    totals[1] += usize::from(c.heat > 0.);
                    totals[2] += usize::from(c.efficiency > 0.);
                    totals[3] += usize::from(c.efficiency > 0. && c.heat == 0.);
                }
            }
        }
    }
    assert_eq!(totals, [18432, 11106, 7870, 374]);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(PathBuf::from(dir).join("heat-turrets.bin"), trace).unwrap();
    }
}
