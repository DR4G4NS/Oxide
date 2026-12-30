//! Exercise the same ore beam on core ships and possessed units. Include
//! delayed pickups that finish under a different controller.
use super::{authority_tests::session, builder_tests::builder_world, mining, wave_tests::place};
use crate::{
    game::unit_types::{unit_stats, RULES_ENV_DEFAULT},
    network::{
        buildings::construction::{apply_build_plans, simulate_constructions},
        codec::Writes,
        decoders::{BuildPlan, ClientSnapshot},
        outbound::NOOP,
        wire::{
            client_snapshot::{apply_controlled_client_snapshot, publish_input},
            unit_control::apply_unit_control,
        },
        world::EnemyUnit,
    },
    state::administration::Administration,
};
use std::sync::Arc;

const CORE: i32 = (20 << 16) | 20;
const NEAR: i32 = (31 << 16) | 20;
const FAR: i32 = (86 << 16) | 80;
const SECOND: i32 = (85 << 16) | 84;
const WORK: i32 = (90 << 16) | 76;
const MINER: i32 = 810;

fn packet(tick: i32, unit_id: i32, wall: bool) -> ClientSnapshot {
    let far = (201..=760).contains(&tick);
    let position = match tick {
        38..=55 | 356..=384 | 902..=915 => None,
        241..=267 | 773..=790 => Some(NEAR),
        393..=481 | 660..=720 => Some(SECOND),
        522..=534 => Some((80 << 16) | 82),
        _ if far => Some(FAR),
        _ => Some(NEAR),
    };
    let (x, y) = if far { (640., 640.) } else { (200., 160.) };
    let block = if wall { 237 } else { 218 };
    let site = if tick >= 580 { (132 << 16) | 21 } else { WORK };
    let plans = if (540..=629).contains(&tick) {
        vec![BuildPlan {
            position: site,
            block,
            rotation: 0,
            breaking: false,
            config: vec![0],
        }]
    } else {
        Vec::new()
    };
    ClientSnapshot {
        viewport: [0.; 4],
        snapshot_id: tick,
        unit_id,
        dead: false,
        x,
        y,
        velocity_x: 0.,
        velocity_y: 0.,
        mouse_x: x,
        mouse_y: y,
        rotation: 90.,
        base_rotation: 90.,
        boosting: false,
        shooting: false,
        selection: Default::default(),
        building: !(565..=579).contains(&tick),
        plans,
        mining_position: position,
    }
}

fn mining_replay(managed: bool) -> Vec<u8> {
    let admin = Administration::with_file("target/test-player-mining/admin.json".into());
    let mut data = vec![];
    let mut counts = [0usize; 8];
    for kind in [6, 7, 20, 21, 22, 35, 36, 37, 58, 59, 60] {
        let stats = unit_stats(kind).unwrap();
        let wall = stats.mine_walls;
        let core = match kind {
            35..=37 => 339 + kind - 35,
            58..=60 => 342 + kind - 58,
            _ => 339,
        };
        for avatar in [false, true] {
            if avatar && !matches!(kind,35..=37|58..=60) {
                continue;
            }
            let mut w = builder_world();
            for (pos, overlay) in [
                (NEAR, if wall { 177 } else { 167 }),
                (FAR, if wall { 177 } else { 167 }),
                (SECOND, if wall { 179 } else { 168 }),
            ] {
                let i = ((pos as i16 as i32) * w.width + (pos >> 16)) as usize;
                w.overlays[i] = overlay;
                if wall {
                    w.base_blocks[i] = 80;
                }
            }
            let w = Arc::new(w);
            {
                let mut r = w.wave_rules.write();
                r.waves_enabled = false;
                r.enemy_core_build_radius = 0.;
                r.planet = if wall { "erekir" } else { "serpulo" }.into();
                r.env = if wall { 17 } else { RULES_ENV_DEFAULT };
                r.core_incinerates = false;
            }
            let sector = if wall { "erekir-10" } else { "serpulo-170" };
            data.write_bool(managed).unwrap();
            if managed {
                crate::network::simulation::campaign::test_base(&w, sector);
            }
            place(&w, CORE, core, 1);
            *w.game_state.core_items.write() = vec![0; 22];
            let max = crate::network::core_inventory::core_item_capacity(&w, 1);
            let item = mining::unit_mine_result(&w, stats, NEAR).unwrap().0;
            let second = mining::unit_mine_result(&w, stats, SECOND).unwrap().0;
            let mut actor = session(7);
            actor.x = 200.;
            actor.y = 160.;
            if !avatar {
                w.enemies.insert(
                    MINER,
                    EnemyUnit {
                        id: MINER,
                        unit_type: kind,
                        team: 1,
                        x: 200.,
                        y: 160.,
                        move_speed: stats.speed,
                        health: stats.health,
                        ..Default::default()
                    },
                );
                apply_unit_control(&w, &mut actor, 2, MINER).unwrap();
            }
            let key = if avatar { actor.unit_id } else { MINER };
            w.player_sessions.insert(actor.unit_id, actor.clone());
            data.write_s(kind).unwrap();
            data.write_bool(avatar).unwrap();
            data.write_i(key).unwrap();
            data.write_i(max).unwrap();
            data.write_s(item).unwrap();
            data.write_s(second).unwrap();
            counts[0] += 1;
            let mut carried = 0;
            for tick in 1..=960 {
                let delta = [1., 0.5, 1.25, 0.75, 2., 1., 1.][tick as usize % 7];
                let global = match tick {
                    109..=140 => 0.,
                    142..=194 => 1.5,
                    640..=680 => 1.17,
                    _ => 1.,
                };
                let team = if (401..=685).contains(&tick) { 1.3 } else { 1. };
                let stock = match tick {
                    107 | 838 => max,
                    169 | 882 => 0,
                    _ => -1,
                };
                let swap = !avatar && matches!(tick, 216 | 304 | 412 | 647 | 779 | 881);
                let send = !swap
                    && (tick % 11 == 1
                        || matches!(
                            tick,
                            38 | 56
                                | 201
                                | 241
                                | 268
                                | 356
                                | 385
                                | 393
                                | 482
                                | 522
                                | 535
                                | 540
                                | 565
                                | 580
                                | 630
                                | 660
                                | 721
                                | 761
                                | 773
                                | 791
                                | 902
                                | 916
                        ));
                if stock >= 0 {
                    w.game_state.core_items.write()[item as usize] = stock;
                }
                {
                    let mut rules = w.wave_rules.write();
                    rules.unit_mine_speed_multiplier = global;
                    rules
                        .team_rules
                        .entry(1)
                        .or_default()
                        .unit_mine_speed_multiplier = team;
                }
                data.write_f(delta).unwrap();
                data.write_f(global).unwrap();
                data.write_f(team).unwrap();
                data.write_i(stock).unwrap();
                data.write_bool(swap).unwrap();
                data.write_bool(send).unwrap();
                *w.game_state.simulation_time.write() += delta;
                mining::advance_mining_transfers(&w, delta);
                actor = w.player_sessions.get(&actor.unit_id).unwrap().clone();
                if swap {
                    counts[2] += 1;
                    counts[3] +=
                        usize::from(!w.game_state.extras.pending_mined_items.lock().is_empty());
                    w.player_sessions.remove(&actor.unit_id);
                    super::switch_player_unit(&w, &mut actor, None);
                    actor = session(actor.id + 1);
                    apply_unit_control(&w, &mut actor, 2, MINER).unwrap();
                }
                if send {
                    let input = packet(tick, key, wall);
                    data.write_f(input.x).unwrap();
                    data.write_f(input.y).unwrap();
                    data.write_i(input.mining_position.unwrap_or(-1)).unwrap();
                    data.write_i(input.plans.first().map_or(-1, |p| p.position))
                        .unwrap();
                    data.write_bool(input.building).unwrap();
                    apply_controlled_client_snapshot(&mut actor, &input, &w, false, 100, None);
                    publish_input(&w, &mut actor);
                    if stats.build_speed > 0. {
                        apply_build_plans(
                            &mut actor,
                            &input.plans,
                            &w,
                            &NOOP,
                            &admin,
                            input.building,
                        )
                        .unwrap();
                    }
                }
                let before = w.game_state.core_items.read()[item as usize];
                mining::player::simulate(&w, &NOOP, delta);
                simulate_constructions(&w, &NOOP, delta);
                let live = w.player_sessions.get(&actor.unit_id).unwrap().clone();
                let mut timer = live.mining_progress;
                if !avatar {
                    let u = w.enemies.get(&key).unwrap();
                    timer = u.mine_progress;
                    assert_eq!(
                        super::unit_fields::stack_record(&u),
                        super::valid_item_stack(live.carried_item, live.carried_amount)
                    );
                    assert_eq!(timer, live.mining_progress);
                }
                let stock = w.game_state.core_items.read()[item as usize];
                data.write_i(live.mining_position.unwrap_or(-1)).unwrap();
                data.write_f(timer).unwrap();
                data.write_s(super::valid_item_stack(live.carried_item, live.carried_amount).0)
                    .unwrap();
                data.write_i(live.carried_amount).unwrap();
                data.write_i(stock).unwrap();
                data.write_i(w.game_state.core_items.read()[second as usize])
                    .unwrap();
                if managed {
                    let c = w.game_state.extras.campaign.lock();
                    let f = &c.bases[sector].freight;
                    for i in [item, second] {
                        data.write_i(f.production_delta(i as usize)).unwrap();
                        data.write_i(f.core_delta(i as usize)).unwrap();
                    }
                }
                counts[1] += 1;
                counts[4] += (stock - before) as usize;
                counts[5] += live.carried_amount.saturating_sub(carried).max(0) as usize;
                counts[6] += usize::from(live.mining_position.is_some());
                counts[7] += usize::from(!send && stock != before);
                carried = live.carried_amount;
            }
        }
    }
    // Cases, ticks, changes of owner, switches with cargo still in flight,
    // items sent to cores, pickups, beam ticks, deposits without fresh input.
    if managed {
        // The requested walls are still locked, so work never interrupts mining.
        assert_eq!(counts, [17, 16320, 66, 32, 436, 707, 13248, 405]);
    } else {
        assert_eq!(counts, [17, 16320, 66, 33, 437, 666, 13286, 406]);
    }
    data
}

#[test]
fn player_mining_keeps_unit_timers_and_delayed_cargo_across_handoffs() {
    let mut data = mining_replay(false);
    data.extend(mining_replay(true));
    if let Some(dir) = std::env::var_os("OXIDE_PLAYER_ORE_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("player-ore.bin"), data).unwrap();
    }
}

#[test]
fn miners_and_builders_require_a_live_core_even_when_the_map_started_empty() {
    let mut w = super::authority_tests::authority_world();
    w.core_position = 0;
    let mut unit = EnemyUnit {
        team: 1,
        unit_type: 58,
        ..Default::default()
    };
    *w.game_state.core_health.write() = 0.;
    assert_eq!(mining::nearest_mining_core(&w, &unit), None);
    // A single-core save without a team list still has an authoritative
    // health mirror. Zero is also a valid packed position in those saves.
    *w.game_state.core_health.write() = 100.;
    assert_eq!(mining::nearest_mining_core(&w, &unit), Some((0, 0., 0.)));
    unit.team = 2;
    assert_eq!(mining::nearest_mining_core(&w, &unit), None);
    unit.team = 1;
    w.strategy.map_has_cores = true;
    assert_eq!(mining::nearest_mining_core(&w, &unit), None);
}
