//! Release callbacks run before buildings. The processor fills a barrel
//! and drains the receiver. A delivery is visible after the projectile pass.
use super::*;
use crate::network::{
    buildings::{activity, block_footprint, driver, placement::after_placement},
    combat::simulate_projectiles,
    economy::inventory_total,
    outbound::NOOP,
};
use std::collections::HashMap;

const POS: [i32; 3] = [(8 << 16) | 14, (24 << 16) | 14, (16 << 16) | 17];
const PROGRAM: &str = "getblock building barrel 8 14
getblock building receiver 24 14
sensor remaining barrel @copper
sensor delivered receiver @copper
sensor reloaded barrel @progress
setprop @copper barrel 100
setprop @copper receiver 0
end";

#[test]
fn mass_driver_progress_and_projectile_delivery_share_the_processor_order() {
    let mut trace = Vec::new();
    trace.write_utf(PROGRAM).unwrap();
    let mut totals = [0; 3];
    for varying in [false, true] {
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [2, 0, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 1, 0],
        ] {
            let world = logic_test_world("driver turns");
            for (seq, &i) in order.iter().enumerate() {
                let position = POS[i];
                let block = if i == 2 { 443 } else { 271 };
                let config = match i {
                    0 => driver::config(position, POS[1]).unwrap(),
                    1 => vec![0],
                    _ => config(PROGRAM, &[]),
                };
                let occupied = block_footprint(&world, position, block).unwrap();
                for &cell in &occupied {
                    assert!(world.tile_footprint.insert(cell, position).is_none());
                }
                world.tiles.insert(
                    position,
                    DynamicTile {
                        position,
                        block,
                        occupied,
                        team: 1,
                        generation: seq as u64 + 1,
                        config: config.clone(),
                        ..Default::default()
                    },
                );
                after_placement(&world, position, &config);
                trace.write_b(i as u8).unwrap();
            }
            for tick in 0..480 {
                let dt = if varying {
                    [0.5, 1., 1.25, 1.5, 2.][tick % 5]
                } else {
                    1.
                };
                *world.game_state.simulation_time.write() += dt;
                trace.write_f(dt).unwrap();
                let mut power = HashMap::new();
                for (i, &pos) in POS[..2].iter().enumerate() {
                    let supply = if varying {
                        [1., 0.5, 1., 0., 1.][((tick + i * 11) / 26) % 5]
                    } else {
                        1.
                    };
                    power.insert(pos, supply);
                    trace.write_f(supply).unwrap();
                    let mut t = world.tiles.get_mut(&pos).unwrap();
                    t.power_stored = supply;
                    t.enabled = !(206..227).contains(&(tick + i * 17));
                    trace.write_bool(t.enabled).unwrap();
                }
                activity::simulate_active_buildings(&world, &NOOP, dt, &power);
                simulate_projectiles(&world, &NOOP, dt);
                {
                    let state = world.logic_executors.get(&POS[2]).unwrap();
                    for name in ["remaining", "delivered", "reloaded"] {
                        trace.write_f(var_num(&state, name) as f32).unwrap();
                    }
                    totals[0] += var_num(&state, "delivered") as i32;
                    totals[1] += i32::from(var_num(&state, "remaining") == 0.);
                }
                for &pos in &POS[..2] {
                    let t = world.tiles.get(&pos).unwrap();
                    let d = driver::Driver::of(&t);
                    trace.write_i(inventory_total(&t.inventory)).unwrap();
                    trace.write_b(d.phase).unwrap();
                    trace.write_f(d.reload).unwrap();
                    trace.write_f(t.mass_driver_rotation).unwrap();
                    trace.write_i(t.mass_driver_waiting.len() as i32).unwrap();
                }
                let count = world.projectiles.len() as i32;
                totals[2] += count;
                trace.write_i(count).unwrap();
            }
        }
    }
    assert_eq!(totals, [1800, 54, 581]);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("driver-turns.bin"), trace).unwrap();
    }
}
