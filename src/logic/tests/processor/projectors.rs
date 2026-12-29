//! A processor, two targets and a projector share one live building group.
//! The idle belt leaves that group before the first repair or speed pulse.
use super::*;
use crate::{
    game::building::projector,
    network::{
        buildings::{activity, block_footprint, placement::after_placement, projector::Projector},
        outbound::NOOP,
    },
};
use std::collections::HashMap;

const PROGRAM: &str = "getblock building gun 15 15
getblock building belt 11 11
sensor gunhp gun @health
sensor belthp belt @health
sensor gunspeed gun @timescale
sensor beltspeed belt @timescale
op add turns turns 1
end";
const POS: [i32; 4] = [
    (11 << 16) | 15,
    (15 << 16) | 15,
    (11 << 16) | 11,
    (15 << 16) | 11,
];

#[test]
fn projector_pulses_apply_at_their_own_turn_and_preserve_sleeping_belts() {
    let mut trace = Vec::new();
    trace.write_utf(PROGRAM).unwrap();
    let mut totals = [0; 4];
    let mut gaps = 0;
    for block in 245..=248 {
        let spec = projector(block).unwrap();
        for varying in [false, true] {
            for order in [[3, 0, 1, 2], [1, 0, 3, 2], [2, 3, 0, 1], [0, 2, 1, 3]] {
                let world = logic_test_world("projector turns");
                trace.write_s(block).unwrap();
                let mut ages = [0; 4];
                for (seq, &i) in order.iter().enumerate() {
                    let position = POS[i];
                    let kind = [block, 349, 257, 443][i];
                    let config = if i == 3 {
                        config(PROGRAM, &[])
                    } else {
                        vec![0]
                    };
                    let occupied = block_footprint(&world, position, kind).unwrap();
                    for &cell in &occupied {
                        assert!(world.tile_footprint.insert(cell, position).is_none());
                    }
                    ages[i] = seq as u64 + 1;
                    world.tiles.insert(
                        position,
                        DynamicTile {
                            position,
                            block: kind,
                            occupied,
                            team: 1,
                            generation: ages[i],
                            config: config.clone(),
                            ..Default::default()
                        },
                    );
                    after_placement(&world, position, &config);
                    trace.write_b(i as u8).unwrap();
                }
                {
                    let mut root = world.tiles.get_mut(&POS[0]).unwrap();
                    root.inventory = spec.items().map(|item| (item, 3)).collect();
                    root.building_data = Some(Box::new(BuildingData::Projector(Projector {
                        charge: Some(0.),
                        ..Default::default()
                    })));
                }
                world.tiles.get_mut(&POS[1]).unwrap().health = 70.;
                world.tiles.get_mut(&POS[2]).unwrap().health = 25.;
                let group = &world.game_state.extras.buildings;
                // A 1.11-tick delta crosses the 61-tick expiry just before
                // the next 60-tick charge completes (55 * 1.11 = 61.05).
                let duration = if block == 247 { 300 } else { 240 };
                trace.write_s(duration).unwrap();
                for tick in 0..duration as usize {
                    let dt = if tick >= 240 {
                        1.11
                    } else if varying {
                        [0.25, 1.75, 1., 2.][tick % 4]
                    } else {
                        1.
                    };
                    trace.write_f(dt).unwrap();
                    *world.game_state.simulation_time.write() += dt;
                    let power = HashMap::from([(POS[0], f32::from(tick >= 80))]);
                    {
                        let mut root = world.tiles.get_mut(&POS[0]).unwrap();
                        root.enabled = !(108..116).contains(&tick);
                        if matches!(tick, 80 | 151 | 240) {
                            let Some(BuildingData::Projector(p)) =
                                root.building_data.as_deref_mut()
                            else {
                                panic!()
                            };
                            p.heat = 1.;
                            p.charge = Some(spec.reload - 0.25);
                        }
                    }
                    if tick == 115 {
                        group.lock().wake(POS[2], ages[2]);
                    }
                    if matches!(tick, 4 | 167) {
                        world
                            .tiles
                            .get_mut(&POS[1])
                            .unwrap()
                            .modifiers
                            .apply_slowdown(0.5, 5.25);
                    }
                    activity::simulate_active_buildings(&world, &NOOP, dt, &power);
                    {
                        let state = world.logic_executors.get(&POS[3]).unwrap();
                        for name in ["gunhp", "belthp", "gunspeed", "beltspeed", "turns"] {
                            trace.write_f(var_num(&state, name) as f32).unwrap();
                        }
                    }
                    for i in [1, 2] {
                        let active = group.lock().slot(POS[i], ages[i]).is_some();
                        let t = world.tiles.get(&POS[i]).unwrap();
                        trace.write_f(t.health).unwrap();
                        trace.write_f(t.modifiers.time_scale).unwrap();
                        trace.write_f(t.modifiers.remaining_ticks).unwrap();
                        trace.write_bool(active).unwrap();
                        if tick >= 244 && i == 1 && t.modifiers.time_scale == 1. {
                            gaps += 1;
                        }
                        totals[0] += i32::from(!active);
                        totals[1] += i32::from(!active && t.modifiers.time_scale > 1.);
                        totals[2] += i32::from(t.modifiers.time_scale > 1.);
                        totals[3] += i32::from(t.health > if i == 1 { 70. } else { 25. });
                    }
                }
            }
        }
    }
    assert_eq!(totals, [3136, 560, 5352, 5120]);
    assert_eq!(gaps, 4);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join("projector-turns.bin"),
            trace,
        )
        .unwrap();
    }
}
