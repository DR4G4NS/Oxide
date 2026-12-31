//! The processor can see the construction state before or after work.
//! Respawning a dummy also competes for the same group cursor.
use super::*;
use crate::engine::typeio::TeamBlockPlan;
use crate::network::{
    buildings::{
        activity, base, block_footprint, build_tower, construction::add_team_plan, dummy::Dummy,
        placement::after_placement,
    },
    economy::{prune_tethers, stored_liquid_amount},
    outbound::NOOP,
};
use std::collections::HashMap;

const PROGRAM: &str = "getblock building tower 14 15
getblock building pedestal 10 10
sensor progress tower @efficiency
sensor tank tower @nitrogen
sensor targetX tower @buildX
sensor targetY tower @buildY
sensor dummyOn pedestal @efficiency
end";
const POS: [i32; 3] = [(14 << 16) | 15, (10 << 16) | 10, (23 << 16) | 14];

#[test]
fn construction_and_dummy_recovery_run_in_building_order() {
    let mut trace = Vec::new();
    trace.write_utf(PROGRAM).unwrap();
    let mut totals = [0; 4];
    for global in [true, false] {
        for varying in [false, true] {
            for order in [
                [0, 1, 2],
                [0, 2, 1],
                [1, 0, 2],
                [1, 2, 0],
                [2, 0, 1],
                [2, 1, 0],
            ] {
                let mut w = logic_test_world("tower turns");
                w.floors.fill(33);
                trace.write_bool(global).unwrap();
                w.wave_rules.write().infinite_resources = global;
                w.wave_rules
                    .write()
                    .team_rules
                    .entry(1)
                    .or_default()
                    .infinite_resources = !global;
                for (seq, i) in order.into_iter().enumerate() {
                    let position = POS[i];
                    let block = [252, 419, 443][i];
                    let config = if i == 2 {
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
                let goals = [(6, 19), (20, 23), (25, 8)];
                for (x, y) in goals {
                    let position = i32::from(x) << 16 | i32::from(y);
                    w.tiles.insert(
                        position,
                        DynamicTile {
                            position,
                            team: 1,
                            stored_amount: 218,
                            occupied: vec![position],
                            ..Default::default()
                        },
                    );
                    add_team_plan(
                        &w,
                        1,
                        TeamBlockPlan {
                            x,
                            y,
                            block: 217,
                            rotation: 0,
                            config: vec![0],
                        },
                    );
                }
                for tick in 0..320 {
                    let dt = if varying {
                        [0.25, 1.75, 1., 2.][tick % 4]
                    } else {
                        1.
                    };
                    let supply = [1., 0., 0.25, 0.875, 0.5, 1.][(tick / 25) % 6];
                    let enabled = (tick / 19) % 4 != 2;
                    let refill = matches!(tick, 0 | 125 | 238);
                    let remove = matches!(tick, 51 | 137 | 310);
                    trace.write_f(dt).unwrap();
                    trace.write_f(supply).unwrap();
                    trace.write_bool(enabled).unwrap();
                    trace.write_bool(refill).unwrap();
                    trace.write_bool(remove).unwrap();
                    *w.game_state.simulation_time.write() += dt;
                    {
                        let mut tower = w.tiles.get_mut(&POS[0]).unwrap();
                        tower.enabled = enabled;
                        tower.power_stored = supply;
                        if refill {
                            base::set_liquid(&mut tower, 9, 8.);
                        }
                    }
                    let old = Dummy::get(&w.tiles.get(&POS[1]).unwrap()).id;
                    if remove {
                        w.enemies.remove(&old).unwrap();
                        w.unregister_unit_group(old);
                    }
                    let power = HashMap::from([(POS[0], supply)]);
                    prune_tethers(&w, &NOOP);
                    activity::simulate_active_buildings(&w, &NOOP, dt, &power);
                    {
                        let state = w.logic_executors.get(&POS[2]).unwrap();
                        for name in ["progress", "tank", "targetX", "targetY", "dummyOn"] {
                            let n = var_num(&state, name) as f32;
                            trace.write_f(n).unwrap();
                        }
                    }
                    {
                        let t = w.tiles.get(&POS[0]).unwrap();
                        let eff = build_tower::sample(&t);
                        totals[0] += i32::from(eff > 0.);
                        trace.write_f(eff).unwrap();
                        trace.write_f(stored_liquid_amount(&t, 9)).unwrap();
                        trace.write_bool(t.modifiers.power_ready.unwrap()).unwrap();
                    }
                    let id = Dummy::get(&w.tiles.get(&POS[1]).unwrap()).id;
                    trace.write_bool(id != old).unwrap();
                    totals[1] += i32::from(id != old);
                    assert!(w.enemies.contains_key(&id));
                    for (x, y) in goals {
                        let p = i32::from(x) << 16 | i32::from(y);
                        let target = w.tiles.get(&p).unwrap();
                        trace.write_s(target.block).unwrap();
                        totals[2] +=
                            i32::from(crate::network::buildings::construction::is_construct_block(
                                target.block,
                            ));
                        totals[3] += i32::from(target.block == 217);
                    }
                }
            }
        }
    }
    assert_eq!(totals, [1956, 96, 3060, 14970]);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("tower-turns.bin"), trace).unwrap();
    }
}
