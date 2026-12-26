//! Full queues, partial credit, late material deliveries and control changes.
use super::{authority_tests::session, builder_tests::builder_world, wave_tests::place};
use crate::{
    network::{
        buildings::construction::{
            apply_build_plans, is_construct_block, simulate_breaks, simulate_constructions,
        },
        codec::Writes,
        decoders::BuildPlan,
        outbound::NOOP,
        world::{ControlledUnit, EnemyUnit, UnitAuthority},
    },
    state::administration::Administration,
};
use std::sync::{atomic::Ordering, Arc};

const CORE: i32 = (20 << 16) | 20;
const SITES: [(i32, i32, i16); 8] = [
    (80, 61, 217),
    (56, 60, 216),
    (65, 63, 218),
    (59, 63, -1),
    (66, 57, 257),
    (57, 67, 220),
    (71, 64, 216),
    (52, 61, 216),
];

fn plans(mode: u8) -> Vec<BuildPlan> {
    let mut list: Vec<_> = SITES
        .into_iter()
        .map(|(x, y, block)| BuildPlan {
            position: (x << 16) | y,
            block,
            breaking: block < 0,
            rotation: if block == 257 { 2 } else { 0 },
            config: vec![0],
        })
        .collect();
    if mode == 13 {
        list.rotate_left(3);
    }
    if mode == 12 {
        list.rotate_left(4);
    }
    list
}

#[test]
fn ordered_player_plans_share_one_beam_and_revisit_starved_out_of_range_and_obstructed_sites() {
    let external = std::env::var("OXIDE_PLACEMENT_FIXTURES").ok();
    let mut data = Vec::new();
    let admin = Administration::with_file(
        std::env::temp_dir().join(format!("oxide-queues-{}.json", std::process::id())),
    );
    let mut cases = 0;
    let mut completed = 0;
    let mut ticks = 0;
    for kind in [35, 37, 23, 7] {
        for mode in 0..20u8 {
            let world = Arc::new(builder_world());
            let mut builder = session(7);
            let unlimited = matches!(mode, 1 | 2);
            world
                .game_state
                .infinite_resources
                .store(unlimited, Ordering::Relaxed);
            {
                let mut r = world.wave_rules.write();
                r.waves_enabled = false;
                r.enemy_core_build_radius = 0.;
                r.instant_build = mode == 2;
                r.infinite_resources = unlimited;
                r.team_rules.entry(1).or_default().infinite_resources = mode == 3;
                r.build_speed_multiplier = if mode == 18 { 20. } else { 4. };
                r.derelict_repair = true;
            }
            if mode != 14 {
                place(&world, CORE, if kind == 37 { 341 } else { 339 }, 1);
            }
            place(&world, (59 << 16) | 63, 216, 1);
            place(&world, (52 << 16) | 61, 216, 1);
            if mode == 11 {
                place(&world, (80 << 16) | 61, 219, 2);
            }
            if mode == 12 {
                place(&world, (66 << 16) | 57, 257, 1);
            }
            if mode == 16 {
                place(&world, (80 << 16) | 61, 217, 0);
            }
            let mut stock = vec![500; 22];
            if matches!(mode, 4 | 5 | 18) {
                stock[0] = match mode {
                    4 => 0,
                    5 => 5,
                    _ => 14,
                };
            }
            if mode == 5 {
                stock[2] = 0;
                stock[10] = 0;
            }
            *world.game_state.core_items.write() = stock;
            builder.x = if mode == 6 { 384. } else { 520. };
            builder.y = 480.;
            if kind == 37 {
                builder.docked_type = Some(37);
            }
            if kind == 23 || kind == 7 {
                builder.controlled_unit = ControlledUnit::Standard(810);
                world.enemies.insert(
                    810,
                    EnemyUnit {
                        id: 810,
                        team: 1,
                        unit_type: kind,
                        authority: UnitAuthority::Player {
                            player_id: builder.id,
                        },
                        health: 100.,
                        x: builder.x,
                        y: builder.y,
                        elevation: if kind == 23 { 1. } else { 0. },
                        ..Default::default()
                    },
                );
            }
            if mode == 8 {
                world.enemies.insert(
                    909,
                    EnemyUnit {
                        id: 909,
                        team: 2,
                        unit_type: 0,
                        health: 100.,
                        x: 644.,
                        y: 492.,
                        ..Default::default()
                    },
                );
            }
            let plans = plans(mode);
            data.write_s(kind).unwrap();
            data.write_b(mode).unwrap();
            for tick in 1..=300 {
                if tick == 41 && mode == 7 || tick == 125 && matches!(mode, 6 | 7) {
                    builder.x = if tick == 41 { 170. } else { 520. };
                    if let Some(mut u) = world.enemies.get_mut(&810) {
                        u.x = builder.x;
                    }
                }
                if tick == 85 && mode == 8 {
                    world.enemies.remove(&909);
                }
                if tick == 101 && matches!(mode, 4 | 5 | 18) {
                    *world.game_state.core_items.write() = vec![500; 22];
                }
                if tick == 40 && mode == 19 {
                    world.game_state.core_items.write()[0] = 0;
                }
                if tick == 190 && mode == 19 {
                    world.game_state.core_items.write()[0] = 500;
                }
                let paused = mode == 9 && (30..100).contains(&tick);
                let refresh = tick == 1
                    || mode == 9 && matches!(tick, 30 | 100)
                    || mode == 15 && tick % 11 == 0
                    || mode == 17 && matches!(tick, 30 | 125);
                world
                    .player_sessions
                    .insert(builder.unit_id, builder.clone());
                if refresh {
                    let commands = if mode == 17 && tick == 30 {
                        &[][..]
                    } else {
                        plans.as_slice()
                    };
                    apply_build_plans(&mut builder, commands, &world, &NOOP, &admin, !paused)
                        .unwrap();
                }
                let delta = if mode == 10 {
                    [0.25, 0.25, 0.5, 1.5, 2.75, 16.][(tick - 1) % 6]
                } else {
                    1.
                };
                simulate_constructions(&world, &NOOP, delta);
                simulate_breaks(&world, &NOOP, delta);
                let q = world
                    .strategy
                    .player_plans
                    .get(&builder.unit_id)
                    .unwrap()
                    .clone();
                if tick == 1 && mode == 0 && kind == 35 {
                    assert_eq!(q.plans.len(), 7);
                    assert_eq!(world.pending_builds.len(), 1);
                    assert!(world.pending_breaks.is_empty());
                    assert!(world.pending_builds.contains_key(&plans[0].position));
                }
                if tick == 1 && mode == 8 {
                    assert_eq!(q.plans[0].position, plans[1].position);
                }
                if tick == 1 && mode == 6 {
                    assert_eq!(q.plans[0].position, plans[1].position);
                }
                if mode == 14 {
                    assert!(world.pending_builds.is_empty() && world.pending_breaks.is_empty());
                }
                if mode == 10 && tick < 3 {
                    assert!(world.pending_builds.is_empty());
                }
                if tick == 300 && q.plans.is_empty() {
                    completed += 1;
                }
                data.write_f(q.credit).unwrap();
                let visible = if let Some(id) = builder.controlled_unit.standard_id() {
                    world.enemies.get(&id).unwrap().build_plans.clone()
                } else {
                    crate::network::wire::encode::player_builder_plans(&builder, Some(&world))
                };
                assert_eq!(q.plans, visible);
                let mut frame = Vec::new();
                crate::network::wire::encode::write_unit_plans_queue(&mut frame, &visible, true)
                    .unwrap();
                data.write_s(frame.len() as i16).unwrap();
                data.extend(frame);
                for (x, y, _) in SITES {
                    let tile = world.tiles.get(&((x << 16) | y));
                    let block = tile.as_ref().map_or(0, |t| t.block);
                    data.write_s(block).unwrap();
                    data.write_f(
                        tile.as_ref()
                            .filter(|t| is_construct_block(t.block))
                            .map_or(0., |t| t.production_progress),
                    )
                    .unwrap();
                    data.write_b(tile.as_ref().map_or(0, |t| t.team)).unwrap();
                    data.write_b(
                        tile.as_ref()
                            .filter(|t| t.block == 257)
                            .map_or(0, |t| t.rotation),
                    )
                    .unwrap();
                }
                for id in [0, 2, 10] {
                    data.write_i(world.game_state.core_items.read()[id])
                        .unwrap();
                }
                ticks += 1;
            }
            cases += 1;
        }
    }
    eprintln!("player queues cases={cases} ticks={ticks} completed={completed}");
    assert_eq!((cases, ticks), (80, 24000));
    assert_eq!(completed, 76);
    if let Some(dir) = external {
        std::fs::write(format!("{dir}/player-queues.bin"), data).unwrap();
    }
}

fn match_world() -> Arc<crate::network::world::DynamicWorld> {
    let world = Arc::new(builder_world());
    world.wave_rules.write().infinite_resources = false;
    world
        .game_state
        .infinite_resources
        .store(false, Ordering::Relaxed);
    *world.game_state.core_items.write() = vec![500; 22];
    place(&world, CORE, 339, 1);
    world
}

#[test]
fn queued_work_stops_at_disconnect_controller_change_or_rekey_and_can_be_adopted() {
    let admin = Administration::with_file(
        std::env::temp_dir().join(format!("oxide-disconnect-{}.json", std::process::id())),
    );
    for breaking in [true, false] {
        for event in 0..5 {
            let world = match_world();
            let mut actor = session(3);
            actor.x = 520.;
            actor.y = 480.;
            actor.controlled_unit = ControlledUnit::Standard(810);
            world.enemies.insert(
                810,
                EnemyUnit {
                    id: 810,
                    team: 1,
                    unit_type: 23,
                    authority: UnitAuthority::Player {
                        player_id: actor.id,
                    },
                    health: 100.,
                    x: actor.x,
                    y: actor.y,
                    elevation: 1.,
                    ..Default::default()
                },
            );
            let mut plan = plans(0)[0].clone();
            if breaking {
                place(&world, plan.position, plan.block, 1);
                plan.breaking = true;
                plan.block = -1;
            }
            world.player_sessions.insert(actor.unit_id, actor.clone());
            apply_build_plans(
                &mut actor,
                std::slice::from_ref(&plan),
                &world,
                &NOOP,
                &admin,
                true,
            )
            .unwrap();
            for _ in 0..9 {
                simulate_constructions(&world, &NOOP, 1.);
                simulate_breaks(&world, &NOOP, 1.);
            }
            let site = || {
                let t = world.tiles.get(&plan.position).unwrap();
                assert!(is_construct_block(t.block));
                (
                    t.production_progress,
                    t.payload_accum.clone(),
                    world.game_state.core_items.read().clone(),
                )
            };
            let previous = site();
            assert!(previous.0 > 0. && previous.0 < 1.);
            match event {
                0 => {
                    world.player_sessions.remove(&actor.unit_id);
                    crate::network::buildings::plans::pause_player_build_queue(&world, &actor);
                }
                1 => {
                    crate::network::units::switch_player_unit(&world, &mut actor, None);
                    world.player_sessions.insert(actor.unit_id, actor.clone());
                }
                2 => {
                    world.player_sessions.remove(&actor.unit_id);
                }
                3 => {
                    world
                        .player_sessions
                        .get_mut(&actor.unit_id)
                        .unwrap()
                        .controlled_unit = ControlledUnit::Building(CORE);
                }
                _ => {
                    world.enemies.remove(&810);
                    crate::network::units::detach_unit_control(&world, 810);
                }
            }
            for _ in 0..30 {
                simulate_constructions(&world, &NOOP, 1.);
                simulate_breaks(&world, &NOOP, 1.);
            }
            assert!(!world.strategy.player_plans.contains_key(&actor.unit_id));
            assert_eq!(site(), previous, "event={event} breaking={breaking}");
            let mut next = session(11);
            next.x = 520.;
            next.y = 480.;
            world.player_sessions.insert(next.unit_id, next.clone());
            apply_build_plans(
                &mut next,
                std::slice::from_ref(&plan),
                &world,
                &NOOP,
                &admin,
                true,
            )
            .unwrap();
            simulate_constructions(&world, &NOOP, 1.);
            simulate_breaks(&world, &NOOP, 1.);
            let after = site();
            assert!(if breaking {
                after.0 < previous.0
            } else {
                after.0 > previous.0
            });
        }
    }
}

#[test]
fn ordered_player_plans_only_expose_authorized_actions_and_charge_each_worker_once() {
    let admin = Administration::with_file(
        std::env::temp_dir().join(format!("oxide-queue-auth-{}.json", std::process::id())),
    );
    let plans = plans(0);
    let rejected = plans[0].position;
    let target = plans[1].position;
    admin.add_action_filter(Arc::new(move |p| p.tile != Some(rejected)));
    let mut result = Vec::new();
    for workers in [1, 2] {
        let world = match_world();
        for id in 1..=workers {
            let mut actor = session(10 + id);
            actor.x = 520.;
            actor.y = 480.;
            world.player_sessions.insert(actor.unit_id, actor.clone());
            for _ in 0..30 {
                apply_build_plans(&mut actor, &plans[..3], &world, &NOOP, &admin, true).unwrap();
            }
            assert_eq!(
                crate::network::wire::encode::player_builder_plans(&actor, Some(&world)),
                &plans[1..3]
            );
            assert!(world.pending_builds.is_empty());
        }
        for _ in 0..6 / workers {
            simulate_constructions(&world, &NOOP, 1.);
            simulate_breaks(&world, &NOOP, 1.);
        }
        assert!(!world.tiles.contains_key(&rejected));
        assert!(!world.tiles.contains_key(&plans[2].position));
        let site = world.tiles.get(&target).unwrap();
        assert!(site.production_progress > 0.);
        result.push((
            site.production_progress,
            site.payload_accum.clone(),
            world.game_state.core_items.read().clone(),
        ));
    }
    assert_eq!(result[0], result[1]);
}
