use super::*;

const ORE: i32 = (43 << 16) | 100;

#[test]
fn players_mine_after_selecting_plans_and_share_finite_core_capacity_in_live_order() {
    let mut trace = vec![];
    let mut receipts = 0;
    for scenario in 0..15 {
        let mode = scenario % 5;
        for reverse in [false, true] {
            let (mut w, owner, mut plan, _) = setup();
            let out = Events::default();
            let admin = test_admin();
            let core = w.core_position;
            let ore = if mode == 2 { ORIGIN } else { ORE };
            let cell = ((ore as i16 as i32) * w.width + (ore >> 16)) as usize;
            let world = Arc::get_mut(&mut w).unwrap();
            world.floors[cell] = 33;
            world.overlays[cell] = 167;
            world.base_blocks[cell] = 0;
            super::super::super::checkpoint_topology::seed_topology_building(&w, core, 339, 1);
            rebuild_footprints(&w);
            {
                let mut rules = w.wave_rules.write();
                rules.waves_enabled = false;
                rules.can_game_over = false;
                rules.core_incinerates = false;
                rules.enemy_core_build_radius = 0.;
            }
            let limit = crate::network::core_inventory::core_item_capacity(&w, 1);
            trace.write_i(limit).unwrap();
            w.game_state.core_items.write()[0] = match mode {
                0 => limit - 1,
                1 => 0,
                _ => 50,
            };
            let ids = [800, 100];
            for i in if reverse { [1, 0] } else { [0, 1] } {
                let mut p = owner.clone();
                p.unit_id = ids[i];
                p.id = p.unit_id + 1;
                p.uuid = format!("miner-{}", p.unit_id);
                p.x = 320. + 16. * i as f32;
                p.y = 800.;
                if mode == 0 || i == 1 || mode == 3 {
                    p.mining_position = Some(ore);
                    p.mining_progress = 64.;
                }
                register_building_pilot(&w, &p);
                if mode != 0 && i == 0 {
                    plan.block = 216;
                    apply_build_plans(&mut p, std::slice::from_ref(&plan), &w, &out, &admin, true)
                        .unwrap();
                }
            }
            for tick in 1..=160 {
                w.wave_rules.write().editor =
                    (5..10).contains(&scenario) && (tick <= 32 || tick >= 80);
                if scenario >= 10 && matches!(tick % 40, 1 | 16) {
                    use crate::network::units::interpolation::{self, Pose};
                    for (i, id) in ids.iter().enumerate() {
                        let p = w.player_sessions.get(id).unwrap().clone();
                        let mut target = Pose::of(&p, 0.);
                        target.position.0 =
                            if tick % 40 == 1 { 720. } else { 320. } + i as f32 * 16.;
                        let now = std::time::Instant::now();
                        interpolation::reset(&w, &p, now);
                        interpolation::receive(&w, &p, Pose::of(&p, 0.), target, now);
                    }
                }
                if mode == 4 && tick == 40 {
                    w.game_state.core_items.write()[0] = limit - 1;
                }
                let dt = w.game_state.simulation_time.advance(1.);
                crate::network::simulation::frame::update(&w, &out, dt);
                let stock = w.game_state.core_items.read()[0];
                if tick == 1 {
                    match mode {
                        0 => assert_eq!(stock, limit),
                        1 => assert_eq!(w.tiles.contains_key(&ORIGIN), reverse),
                        2 => assert_eq!(
                            w.player_sessions
                                .get(&ids[1])
                                .unwrap()
                                .mining_position
                                .is_some(),
                            reverse
                        ),
                        _ => {}
                    }
                }
                trace.write_i(stock).unwrap();
                for id in ids {
                    let p = w.player_sessions.get(&id).unwrap();
                    trace.write_f(p.x).unwrap();
                    trace.write_i(p.mining_position.unwrap_or(-1)).unwrap();
                    trace.write_f(p.mining_progress).unwrap();
                    trace.write_i(p.carried_amount).unwrap();
                    if p.carried_amount > 0 {
                        receipts += 1;
                    }
                }
                let tile = w.tiles.get(&ORIGIN);
                let (kind, fraction) = tile.as_ref().map_or((0, 0.), |t| {
                    (
                        t.block,
                        if t.block == 216 {
                            1.
                        } else {
                            t.production_progress
                        },
                    )
                });
                trace.write_i(i32::from(kind)).unwrap();
                trace.write_f(fraction).unwrap();
            }
        }
    }
    fixture("mining-turns.bin", &trace);
    assert_eq!(receipts, 1832);
}
