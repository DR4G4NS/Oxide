//! Supply two isolated batteries through a diode and move a ground
//! unit through the door. The monitor may run before, between or after.
use super::*;
use crate::network::{
    buildings::{activity, base, block_footprint, placement::after_placement},
    economy::advance_grid,
    outbound::NOOP,
    units::spawn_unit_world,
};
const POS: [i32; 5] = [
    (10 << 16) | 12,
    (12 << 16) | 12,
    (11 << 16) | 12,
    (16 << 16) | 12,
    (21 << 16) | 12,
];
const PROGRAM: &str = "getblock building left 10 12
getblock building right 12 12
getblock building gate 16 12
sensor back left @totalPower
sensor front right @totalPower
sensor open gate @enabled
sensor solid gate @solid
end";

#[test]
fn door_and_diode_updates_are_visible_at_the_processor_slot() {
    let mut trace = Vec::new();
    trace.write_utf(PROGRAM).unwrap();
    let mut totals = [0; 4];
    for varying in [false, true] {
        for order in [
            [0, 1, 2, 3, 4],
            [0, 1, 2, 4, 3],
            [0, 1, 3, 2, 4],
            [0, 1, 3, 4, 2],
            [0, 1, 4, 2, 3],
            [0, 1, 4, 3, 2],
        ] {
            let mut w = logic_test_world("diode and door");
            w.floors.fill(33);
            for (seq, i) in order.into_iter().enumerate() {
                let position = POS[i];
                let block = [306, 306, 305, 239, 443][i];
                let config = if i == 4 {
                    config(PROGRAM, &[])
                } else {
                    vec![0]
                };
                let occupied = block_footprint(&w, position, block).unwrap();
                for &cell in &occupied {
                    assert!(w.tile_footprint.insert(cell, position).is_none());
                }
                w.tiles.insert(
                    position,
                    DynamicTile {
                        position,
                        block,
                        occupied,
                        team: 1,
                        generation: seq as u64 + 1,
                        config: config.clone(),
                        health: crate::game::content::block_health(block),
                        ..Default::default()
                    },
                );
                after_placement(&w, position, &config);
                trace.write_b(i as u8).unwrap();
            }
            let unit = spawn_unit_world(&w, 0, 1, 128., 96., 90.).unwrap();
            for tick in 0..480 {
                let dt = if varying {
                    [0.25, 1.5, 2., 0.75][tick % 4]
                } else {
                    1.
                };
                *w.game_state.simulation_time.write() += dt;
                let x = if tick % 83 < 35 { 127. } else { 214. };
                w.enemies.get_mut(&unit).unwrap().x = x;
                trace.write_f(dt).unwrap();
                trace.write_f(x).unwrap();
                let flipped = (tick / 33) % 2 == 1;
                let on = tick % 50 < 41;
                let enabled = tick % 79 < 60;
                trace.write_bool(flipped).unwrap();
                trace.write_bool(on).unwrap();
                trace.write_bool(enabled).unwrap();
                {
                    let mut diode = w.tiles.get_mut(&POS[2]).unwrap();
                    diode.enabled = on;
                    diode.rotation = if flipped { 2 } else { 0 };
                }
                w.tiles.get_mut(&POS[3]).unwrap().enabled = enabled;
                for (i, position) in POS.iter().take(2).enumerate() {
                    let supply = if tick % 11 == 0 {
                        if (i == 0) ^ flipped {
                            0.875
                        } else {
                            0.125
                        }
                    } else {
                        -1.
                    };
                    if supply >= 0. {
                        base::read_battery(&mut w.tiles.get_mut(position).unwrap(), supply);
                    }
                    trace.write_f(supply).unwrap();
                }
                let power = advance_grid(&w, dt);
                activity::simulate_active_buildings(&w, &NOOP, dt, &power);
                {
                    let state = w.logic_executors.get(&POS[4]).unwrap();
                    for name in ["back", "front", "open", "solid"] {
                        trace.write_f(var_num(&state, name) as f32).unwrap();
                    }
                }
                let open = w.tiles.get(&POS[3]).unwrap().door_open;
                trace.write_bool(open).unwrap();
                totals[0] += i32::from(open);
                for position in POS.iter().take(2) {
                    let level = base::battery_status(&w.tiles.get(position).unwrap());
                    trace.write_f(level).unwrap();
                    totals[1] += i32::from(level > 0.125 && level < 0.875);
                }
                totals[2] += i32::from(!enabled);
                totals[3] += i32::from(!on);
            }
        }
    }
    assert_eq!(totals, [2736, 10560, 1368, 972]);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("utilities.bin"), trace).unwrap();
    }
}
