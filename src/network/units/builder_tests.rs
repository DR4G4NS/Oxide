mod leaders;
use super::{authority_tests::authority_world, *};
use crate::{
    engine::typeio::TeamBlockPlan,
    network::{
        buildings::construction::{add_team_plan, is_construct_block},
        codec::Writes,
        outbound::NOOP,
        simulation::{simulate_allied_units, simulate_unit_elevation},
        world::DynamicTile,
    },
};

pub(super) fn builder_world() -> DynamicWorld {
    let mut world = authority_world();
    world.width = 144;
    world.height = 144;
    world.floors = vec![33; 144 * 144];
    world.overlays = vec![0; 144 * 144];
    world.base_blocks = vec![0; 144 * 144];
    world.base_centers = vec![false; 144 * 144];
    world
}

pub(super) fn destroyed(world: &DynamicWorld, team: u8, x: i16, y: i16) -> i32 {
    let p = (i32::from(x) << 16) | i32::from(y);
    world.tiles.insert(
        p,
        DynamicTile {
            position: p,
            block: 0,
            stored_amount: 218,
            team,
            occupied: vec![p],
            ..Default::default()
        },
    );
    add_team_plan(
        world,
        team,
        TeamBlockPlan {
            x,
            y,
            rotation: 0,
            block: 217,
            config: vec![0],
        },
    );
    p
}

fn tick(world: &DynamicWorld, t: i32) {
    if t == 1 {
        // Same initial scan phase as CheckBuilderOrders and CheckAssistOrders.
        world
            .game_state
            .extras
            .destruction
            .lock()
            .rand
            .set_seed(1111);
    }
    *world.game_state.simulation_time.write() = 1000. + t as f32;
    collision::sample_motion(world, 1.);
    simulate_allied_units(world, &NOOP, 1.);
    simulate_unit_elevation(world, 1.);
}

#[test]
fn builder_orders_match_credit_flight_resource_stalls_and_completion() {
    let mut data = Vec::new();
    let mut finishes = 0;
    let mut payments = 0;
    for kind in [5, 6, 7, 8, 21, 22, 23, 24, 35, 36, 37] {
        for mode in 0..6 {
            let world = builder_world();
            {
                let mut rules = world.wave_rules.write();
                rules.infinite_resources = mode == 5;
                if mode == 3 {
                    rules.build_cost_multiplier = 1.25;
                    rules.build_speed_multiplier = 0.75;
                    rules
                        .team_rules
                        .entry(1)
                        .or_default()
                        .build_speed_multiplier = 2.;
                }
            }
            let mut stock = if mode == 2 { 5 } else { 500 };
            *world.game_state.core_items.write() = vec![stock; 22];
            let id = spawn_unit_world(&world, kind, 1, 480., 445., 137.).unwrap();
            data.write_i(id).unwrap();
            let mut order = fresh_command_order(id, 2);
            if mode == 1 {
                order.stances = 1 << 6;
            }
            world.unit_orders.insert(id, order);
            let position = if mode == 4 {
                let enemy = spawn_unit_world(&world, 0, 2, 770., 445., 0.).unwrap();
                let mut quiet = fresh_command_order(enemy, 0);
                quiet.stances = 1 << 1;
                world.unit_orders.insert(enemy, quiet);
                (72 << 16) | 59
            } else {
                destroyed(&world, 1, if mode == 0 { 112 } else { 72 }, 59)
            };
            for t in 1..=720 {
                if mode == 2 && t == 193 {
                    world.game_state.core_items.write()[0] = 500;
                }
                tick(&world, t);
                let u = world.enemies.get(&id).unwrap().clone();
                let (block, items) = sample(&world, &u, position, &mut data);
                if items < stock {
                    payments += stock - items;
                }
                stock = items;
                if mode == 4 && t < 120 {
                    assert_eq!((u.velocity_x, u.velocity_y), (0., 0.));
                }
                if mode == 1 {
                    assert_eq!((u.velocity_x, u.velocity_y), (0., 0.));
                }
                if t == 720 && block == 217 {
                    finishes += 1;
                }
            }
        }
    }
    assert_eq!((finishes, payments), (55, 1119));
    if let Ok(dir) = std::env::var("OXIDE_BUILDER_FIXTURES") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/builder-orders.bin"), data).unwrap();
    }
}

#[test]
fn command_builders_charge_only_their_own_team_and_continue_partial_work() {
    let world = builder_world();
    *world.game_state.mode.write() = crate::state::game_state::GameMode::Pvp;
    world.wave_rules.write().pvp = true;
    *world.game_state.core_items.write() = vec![116; 22];
    world.game_state.team_items.insert(5, vec![8; 22]);
    let a = destroyed(&world, 1, 70, 57);
    let b = destroyed(&world, 5, 75, 48);
    let id = spawn_unit_world(&world, 21, 5, 480., 445., 137.).unwrap();
    world.unit_orders.insert(id, fresh_command_order(id, 2));
    for t in 1..=195 {
        tick(&world, t);
    }
    assert_eq!(world.tiles.get(&a).unwrap().block, 0);
    assert_eq!(world.tiles.get(&b).unwrap().block, 6);
    assert_eq!(world.game_state.team_items.get(&5).unwrap()[0], 0);
    assert_eq!(world.game_state.core_items.read()[0], 116);
    world.game_state.team_items.get_mut(&5).unwrap()[0] = 20;
    for t in 196..=400 {
        tick(&world, t);
    }
    let tile = world.tiles.get(&b).unwrap();
    assert_eq!((tile.team, tile.block), (5, 217));
    drop(tile);
    assert_eq!(world.game_state.team_items.get(&5).unwrap()[0], 4);
    assert_eq!(world.game_state.core_items.read()[0], 116);
}

pub(super) fn sample(
    world: &DynamicWorld,
    u: &EnemyUnit,
    position: i32,
    data: &mut Vec<u8>,
) -> (i16, i32) {
    let pos = u.build_plans.first().map_or(-1, |p| p.position);
    let (mut block, mut progress, mut bill) = (0, 0., [0.; 3]);
    if let Some(b) = world.tiles.get(&position) {
        block = b.block;
        if is_construct_block(b.block) {
            progress = b.production_progress;
            bill.copy_from_slice(&b.payload_accum[..3]);
        }
    }
    let items = crate::network::economy::items_for_team(world, u.team)[0];
    for v in [
        u.x,
        u.y,
        u.velocity_x,
        u.velocity_y,
        u.rotation,
        u.elevation,
        pos as f32,
        f32::from(block),
        items as f32,
        progress,
        bill[0],
        bill[1],
        bill[2],
    ] {
        assert!(v.is_finite());
        data.write_f(v).unwrap();
    }

    (block, items)
}

#[test]
fn assistants_share_one_construction_and_follow_a_moving_core_player() {
    let mut data = Vec::new();
    let mut finishes = 0;
    let mut payments = 0;
    for kind in [5, 6, 7, 8, 21, 22, 23, 24, 35, 36, 37] {
        for mode in 0..3 {
            let world = builder_world();
            let mut stock = 500;
            *world.game_state.core_items.write() = vec![stock; 22];
            let (leader, position) = if mode == 2 {
                let actor = super::authority_tests::session(77);
                let id = actor.unit_id;
                world.players.insert(
                    id,
                    crate::network::world::PlayerCombatState {
                        core_kind: None,
                        flag: 0.,
                        payloads: Vec::new(),
                        uuid: actor.uuid.clone(),
                        player_id: actor.id,
                        unit_id: id,
                        x: 580.,
                        y: 510.,
                        health: 100.,
                        shield: 0.,
                        status_effect: -1,
                        status_duration: 0.,
                        statuses: vec![],
                        dead: false,
                        respawn_timer: 0.,
                        team: 1,
                    },
                );
                world.player_sessions.insert(id, actor);
                (id, (84 << 16) | 59)
            } else {
                let position = destroyed(&world, 1, 84, 59);
                let lead = spawn_unit_world(&world, 21, 1, 580., 510., 50.).unwrap();
                world.unit_orders.insert(lead, fresh_command_order(lead, 2));
                (lead, position)
            };
            data.write_i(leader).unwrap();
            let id = spawn_unit_world(
                &world,
                kind,
                1,
                if mode == 1 { 597. } else { 395. },
                412.,
                137.,
            )
            .unwrap();
            data.write_i(id).unwrap();
            let mut order = fresh_command_order(id, 3);
            if mode == 1 {
                order.stances = 1 << 6;
            }
            world.unit_orders.insert(id, order);
            for t in 1..=480 {
                if mode == 2 {
                    let mut player = world.players.get_mut(&leader).unwrap();
                    player.x = 580. + t.min(300) as f32 * 0.5;
                    player.y = 510. + t.min(360) as f32 * 0.625;
                }
                tick(&world, t);
                let u = world.enemies.get(&id).unwrap().clone();
                let (block, items) = sample(&world, &u, position, &mut data);
                if items < stock {
                    payments += stock - items;
                }
                stock = items;
                if t == 480 && block == 217 {
                    finishes += 1;
                }
            }
        }
    }
    assert_eq!((finishes, payments), (22, 528));
    if let Ok(dir) = std::env::var("OXIDE_BUILDER_FIXTURES") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/assist-orders.bin"), data).unwrap();
    }
}

#[test]
fn rebuilding_obeys_ghost_rule_deletion_and_edge_contact() {
    use crate::network::{
        buildings::construction::remove_team_plan, combat::enemy::damage_building,
    };
    for (enabled, delete) in [(false, false), (true, true), (true, false)] {
        let world = builder_world();
        *world.game_state.core_items.write() = vec![60; 22];
        world.wave_rules.write().ghost_blocks = enabled;
        let p = (44 << 16) | 55;
        world.tiles.insert(
            p,
            DynamicTile {
                block: 216,
                team: 1,
                position: p,
                health: 100.,
                occupied: vec![p],
                ..Default::default()
            },
        );
        assert_eq!(damage_building(&world, p, 1000.), Some((true, 0.)));
        assert_eq!(
            world
                .team_build_plans
                .read()
                .teams
                .iter()
                .flat_map(|t| &t.plans)
                .count(),
            usize::from(enabled)
        );
        if delete {
            remove_team_plan(&world, 1, 44, 55);
        }
        let id = spawn_unit_world(&world, 21, 1, 430., 440., 0.).unwrap();
        world.unit_orders.insert(id, fresh_command_order(id, 2));
        let mace = spawn_unit_world(&world, 1, 1, 359.29, 440., 0.).unwrap();
        for t in 1..=10 {
            tick(&world, t);
        }
        assert_eq!(world.tiles.get(&p).unwrap().block, 0);
        world.enemies.get_mut(&mace).unwrap().x = 359.3;
        for t in 11..=150 {
            tick(&world, t);
        }
        let expected = enabled && !delete;
        assert_eq!(
            world.tiles.get(&p).unwrap().block,
            if expected { 216 } else { 0 }
        );
        assert_eq!(
            world.game_state.core_items.read()[0],
            if expected { 54 } else { 60 }
        );
    }
}
