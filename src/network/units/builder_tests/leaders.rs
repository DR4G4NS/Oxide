//! Replay a pilot before a builder in the same unit group. In the three
//! rebuild conflicts, expose the pilot's queue without advancing its work
//! so the builder's own periodic break check is observable in isolation.
use super::*;
use crate::{
    network::{
        buildings::construction::{advance_sites, apply_build_plans, index_world, player_turn},
        units::{authority_tests::session, respawn::fresh_profile, wave_tests::place},
        world::{ControlledUnit, UnitAuthority, UnitBuildPlan},
    },
    state::administration::Administration,
};
use std::sync::Arc;

const SITE: i32 = (84 << 16) | 59;
const WALL: i16 = 217;
const TOWER: i32 = (64 << 16) | 64;

fn supply(w: &DynamicWorld, power: f32) {
    use crate::network::buildings::{base::set_liquid, build_tower};
    set_liquid(&mut w.tiles.get_mut(&TOWER).unwrap(), 9, 10.);
    build_tower::advance(
        w,
        &NOOP,
        1.,
        &std::collections::HashMap::from([(TOWER, power)]),
    );
}

#[test]
fn tower_time_and_assistance_belong_to_the_same_physical_builder() {
    use crate::network::{
        buildings::{build_tower, plans::detach_player_plans},
        simulation::units::builder::leaders,
        world::stamp_new_building,
    };
    use crate::state::game_state::BuilderLead;
    let w = Arc::new(builder_world());
    place(&w, (20 << 16) | 20, 339, 1);
    place(&w, TOWER, 252, 1);
    let old = BuilderLead::Tower {
        position: TOWER,
        generation: w.tiles.get(&TOWER).unwrap().generation,
    };
    let credit = || build_tower::credit(&w, TOWER);
    assert!(leaders::lookup(&w, 1, old).is_some());
    assert!(leaders::lookup(&w, 2, old).is_none());
    supply(&w, 1.);
    assert_eq!(credit(), 1.);
    let mut actor = session(771);
    actor.controlled_unit = ControlledUnit::Building(TOWER);
    w.player_sessions.insert(actor.unit_id, actor.clone());
    supply(&w, 0.);
    assert_eq!(credit(), 1.);
    supply(&w, 1.);
    assert_eq!(credit(), 2.);
    let admin = Administration::with_file(
        std::env::temp_dir().join(format!("oxide-clock-{}.json", std::process::id())),
    );
    apply_build_plans(&mut actor, &[], &w, &NOOP, &admin, true).unwrap();
    supply(&w, 1.);
    player_turn(&w, &NOOP, &actor, 1.);
    assert_eq!(credit(), 3.);
    detach_player_plans(&w, actor.unit_id, actor.id);
    w.player_sessions.remove(&actor.unit_id);
    supply(&w, 1.);
    assert_eq!(credit(), 4.);
    let mut fresh = w.tiles.get(&TOWER).unwrap().clone();
    stamp_new_building(&w, &mut fresh);
    fresh.building_data = None;
    w.tiles.insert(TOWER, fresh);
    assert!(leaders::lookup(&w, 1, old).is_none());
    assert_eq!(credit(), 0.);
}

#[derive(Default)]
struct Coverage {
    tracking: usize,
    removing: usize,
    retired: usize,
    finishes: usize,
    pilots: usize,
    sites: usize,
}

fn run(admin: &Administration, kind: i16, mode: u8, data: &mut Vec<u8>, seen: &mut Coverage) {
    let mut world = Arc::new(builder_world());
    let w = &world;
    {
        let mut rules = w.wave_rules.write();
        rules.waves_enabled = false;
        rules.enemy_core_build_radius = 0.;
        rules.build_speed_multiplier = if (4..=6).contains(&mode) { 0.25 } else { 1. };
    }
    place(w, (20 << 16) | 20, 339, 1);
    *w.game_state.core_items.write() = vec![500; 22];
    let dismantle = matches!(mode, 1 | 7 | 9 | 11 | 13);
    let conflict = matches!(mode, 4..=6);
    if dismantle {
        place(w, SITE, WALL, 1);
    } else if conflict {
        assert_eq!(destroyed(w, 1, 84, 59), SITE);
    }
    let mut pilot = session(77);
    pilot.x = if mode == 5 { 170. } else { 580. };
    pilot.y = 510.;
    let mut avatar = fresh_profile(w, 1, pilot.id, pilot.unit_id, pilot.uuid.clone());
    avatar.core_kind = Some(35);
    avatar.x = pilot.x;
    avatar.y = pilot.y;
    w.players.insert(pilot.unit_id, avatar);
    let lead = if mode >= 10 {
        place(w, TOWER, 252, 1);
        pilot.controlled_unit = ControlledUnit::Building(TOWER);
        TOWER
    } else if mode >= 8 {
        let body = spawn_unit_world(w, 21, 1, pilot.x, pilot.y, 50.).unwrap();
        w.enemies.get_mut(&body).unwrap().authority = UnitAuthority::Player {
            player_id: pilot.id,
        };
        pilot.controlled_unit = ControlledUnit::Standard(body);
        body
    } else {
        pilot.unit_id
    };
    w.player_sessions.insert(pilot.unit_id, pilot.clone());
    let id = spawn_unit_world(w, kind, 1, if mode == 7 { 392. } else { 529. }, 401., 137.).unwrap();
    let command = if conflict || mode == 7 { 2 } else { 3 };
    w.unit_orders.insert(id, fresh_command_order(id, command));
    data.write_i(lead).unwrap();
    data.write_i(id).unwrap();
    index_world(Arc::get_mut(&mut world).unwrap());
    let w = &world;
    let events = crate::network::units::tower_tests::Frames::default();
    if mode >= 10 {
        // Spend the idle powered turn in the building group on both
        // servers. Only the second pair has already sent its empty queue.
        if mode >= 12 {
            apply_build_plans(&mut pilot, &[], w, &NOOP, admin, true).unwrap();
        }
        supply(w, 1.);
        player_turn(w, &events, &pilot, 1.);
    }
    for tick in 1..=420 {
        *w.game_state.simulation_time.write() = 1000. + tick as f32;
        if tick == 1
            || (conflict || mode == 2) && tick == 13
            || mode == 2 && matches!(tick, 31 | 56)
            || mode == 3 && tick == 37
        {
            let breaking = dismantle || conflict || mode == 3 && tick >= 37;
            let plan = UnitBuildPlan {
                position: SITE,
                breaking,
                block: if breaking { -1 } else { WALL },
                config: vec![0],
                ..Default::default()
            };
            let plans = if (conflict || mode == 2) && tick < 13 {
                &[][..]
            } else {
                std::slice::from_ref(&plan)
            };
            apply_build_plans(
                &mut pilot,
                plans,
                w,
                &NOOP,
                admin,
                mode != 6 && !(mode == 2 && tick == 31),
            )
            .unwrap();
            w.player_sessions.insert(pilot.unit_id, pilot.clone());
        }
        collision::sample_motion(w, 1.);
        if mode >= 10 {
            let off = mode >= 12 && (20..70).contains(&tick);
            supply(w, if off { 0. } else { 1. });
        }
        if !conflict {
            player_turn(w, &events, &pilot, 1.);
        }
        if tick == 1 {
            w.game_state.extras.destruction.lock().rand.set_seed(1111);
        }
        simulate_allied_units(w, &events, 1.);
        simulate_unit_elevation(w, 1.);
        advance_sites(w, &events, 1.);
        let u = w.enemies.get(&id).unwrap().clone();
        let (block, _) = sample(w, &u, SITE, data);
        if mode < 10 && (tick == 60 || tick == 360) {
            if is_construct_block(block) {
                seen.sites += 1;
                crate::network::units::player_build_tests::snapshot(w, data);
            } else {
                data.write_s(0).unwrap();
            }
        }
        let mut finishes = events.0.take().into_iter().filter(|packet| {
            matches!(
                packet[0],
                crate::network::protocol::CONSTRUCT_FINISH_PACKET_ID
                    | crate::network::protocol::DECONSTRUCT_FINISH_PACKET_ID
            )
        });
        if let Some(packet) = finishes.next() {
            assert!(finishes.next().is_none());
            seen.finishes += 1;
            let tag = if mode >= 10 { 1 } else { 2 };
            seen.pilots += usize::from(packet[7] == tag && packet[8..12] == lead.to_be_bytes());
            data.write_us(u16::try_from(packet.len()).unwrap()).unwrap();
            data.extend_from_slice(&packet);
        } else {
            data.write_us(0).unwrap();
        }
        let state = *w.game_state.extras.builders.get(&id).unwrap();
        seen.tracking += usize::from(state.primary.is_some());
        seen.removing += usize::from(u.build_plans.first().is_some_and(|p| p.breaking));
        data.write_bool(state.primary.is_some()).unwrap();
        data.write_bool(state.player.is_some()).unwrap();
        data.write_bool(u.build_plans.first().is_some_and(|p| p.breaking))
            .unwrap();
        if conflict {
            let remaining = w
                .team_build_plans
                .read()
                .teams
                .iter()
                .find(|g| g.team == 1)
                .map_or(0, |g| g.plans.len());
            seen.retired += usize::from(remaining == 0);
            data.write_b(remaining as u8).unwrap();
        }
    }
}

// Use the same team and map for two or more simultaneous projects.
// The team tree splits on its sixth member, including the helper.
fn contest(data: &mut Vec<u8>, i: usize) {
    use crate::network::{buildings::construction::work, simulation::units::builder};
    use crate::state::game_state::BuilderLead;
    const SPOTS: [(i16, i16); 12] = [
        (37, 41),
        (68, 64),
        (74, 85),
        (100, 31),
        (30, 105),
        (114, 110),
        (72, 75),
        (58, 51),
        (40, 100),
        (108, 54),
        (90, 100),
        (56, 116),
    ];
    let w = builder_world();
    place(&w, (20 << 16) | 20, 339, 1);
    *w.game_state.core_items.write() = vec![500; 22];
    w.wave_rules.write().waves_enabled = false;
    let count = [2, 4, 5, 6, 9, 12][i / 12];
    data.write_b(count as u8).unwrap();
    for j in 0..count {
        let (x, y) = SPOTS[(i + j) % SPOTS.len()];
        let position = (i32::from(x) << 16) | i32::from(y);
        let id =
            spawn_unit_world(&w, 21, 1, f32::from(x) * 8., f32::from(y) * 8. + 24., 0.).unwrap();
        let plan = UnitBuildPlan {
            position,
            block: WALL,
            config: vec![0],
            ..Default::default()
        };
        let mut body = w.enemies.get(&id).unwrap().clone();
        body.update_building = true;
        body.build_plans.push(plan.clone());
        w.enemies.insert(id, body.clone());
        work::advance(&w, &NOOP, &body, &plan, 0.);
        assert!(w
            .tiles
            .get(&position)
            .is_some_and(|t| is_construct_block(t.block)));
        data.write_i(id).unwrap();
        data.write_s(x).unwrap();
        data.write_s(y).unwrap();
    }
    let id = spawn_unit_world(&w, 21, 1, 540., 545., 137.).unwrap();
    w.unit_orders.insert(id, fresh_command_order(id, 3));
    data.write_i(id).unwrap();
    *w.game_state.simulation_time.write() = 1001.;
    collision::sample_motion(&w, 1.);
    let u = w.enemies.get(&id).unwrap().clone();
    builder::update(&w, &NOOP, &u, 3, 1.);
    let Some(BuilderLead::Unit(lead)) = w.game_state.extras.builders.get(&id).unwrap().primary
    else {
        panic!("no leader in team tree {i}")
    };
    data.write_i(lead).unwrap();

    // A tower searches the same team tree with a smaller radius. A
    // second turn copies the selected unit's plan into the tower.
    place(&w, TOWER, 252, 1);
    for _ in 0..2 {
        *w.game_state.simulation_time.write() += 1.;
        supply(&w, 1.);
    }
    let tower = w.tiles.get(&TOWER).unwrap();
    let plan = crate::network::buildings::build_tower::plan_position(&tower);
    data.write_i(plan.unwrap_or(-1)).unwrap();
}

// A new core ship owns a randomized assistance clock, independent of
// both the rebuild queue and the time elapsed since the game started.
fn clock(kind: i16, seed: i64, start: f32, data: &mut Vec<u8>) {
    use crate::network::{
        buildings::construction::work, simulation::units::builder,
        units::core_builder_tests::scenario,
    };
    use crate::state::game_state::BuilderLead;
    let w = scenario(false);
    *w.game_state.simulation_time.write() = start;
    let other = spawn_unit_world(&w, 21, 2, 580., 510., 50.).unwrap();
    let mut pilot = w.enemies.get(&other).unwrap().clone();
    let task = UnitBuildPlan {
        position: SITE,
        block: WALL,
        config: vec![0],
        ..Default::default()
    };
    pilot.update_building = true;
    pilot.build_plans.push(task.clone());
    w.enemies.insert(other, pilot.clone());
    work::advance(&w, &NOOP, &pilot, &task, 0.);
    assert!(w
        .tiles
        .get(&SITE)
        .is_some_and(|t| is_construct_block(t.block)));
    w.game_state.extras.destruction.lock().rand.set_seed(seed);
    let id = spawn_unit_world(&w, kind, 2, 529., 401., 137.).unwrap();
    data.write_i(other).unwrap();
    data.write_i(id).unwrap();
    if let Some(mut weapons) = w.game_state.extras.weapons.get_mut(&id) {
        for m in &mut weapons.mounts {
            m.reload = 1000000.;
        }
    }
    for t in 1..=40 {
        *w.game_state.simulation_time.write() = start + t as f32;
        collision::sample_motion(&w, 1.);
        let u = w.enemies.get(&id).unwrap().clone();
        assert!(builder::autonomous(&w, &NOOP, &u, 1.));
        let u = w.enemies.get(&id).unwrap().clone();
        sample(&w, &u, SITE, data);
        let lead = w.game_state.extras.builders.get(&id).unwrap().primary;
        data.write_bool(lead == Some(BuilderLead::Unit(other)))
            .unwrap();
    }
}

#[test]
fn commanded_assist_follows_player_queues_and_honours_dismantling() {
    let admin = Administration::with_file(
        std::env::temp_dir().join(format!("oxide-helper-{}.json", std::process::id())),
    );
    let mut data = Vec::new();
    let mut seen = Coverage::default();
    let mut towers = Coverage::default();
    for kind in [5, 21, 22, 24, 36] {
        for mode in 0..14 {
            let counts = if mode < 10 { &mut seen } else { &mut towers };
            run(&admin, kind, mode, &mut data, counts);
        }
    }
    assert_eq!(
        (seen.tracking, seen.removing, seen.retired),
        (3895, 1292, 3292)
    );
    assert_eq!((seen.finishes, seen.pilots, seen.sites), (48, 37, 41));
    assert_eq!((towers.tracking, towers.removing), (753, 367));
    assert_eq!((towers.finishes, towers.pilots), (20, 20));
    for i in 0..72 {
        contest(&mut data, i);
    }
    for kind in [35, 36, 37, 58, 59, 60] {
        for seed in [1, 2, 3, 7, 21, 322, 1111, 1609] {
            for start in [0., 1000.] {
                clock(kind, seed, start, &mut data);
            }
        }
    }
    if let Ok(dir) = std::env::var("OXIDE_BUILDER_FIXTURES") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/lead-orders.bin"), data).unwrap();
    }
}

#[test]
fn immobile_assistants_compare_site_distance_with_their_own_work_range() {
    use crate::network::{
        buildings::construction::{building_world_center, construct_block_id},
        simulation::units::builder,
    };
    use crate::state::game_state::BuilderLead;
    let mut data = vec![];
    let mut accepted = 0;
    for kind in [5, 21, 22, 24] {
        for stopped in [false, true] {
            for free in [false, true] {
                // Flight wobble depends on ID modulo ten. Exercise every
                // phase at the rim and both sides of it without rounding.
                for (phase, extra) in [-80., -0.125, 0.125, 96.]
                    .into_iter()
                    .map(|d| (0, d))
                    .chain((0..10).map(|phase| (phase, 0.)))
                {
                    let w = builder_world();
                    place(&w, (20 << 16) | 20, 339, 1);
                    *w.game_state.core_items.write() = vec![500; 22];
                    w.wave_rules.write().waves_enabled = false;
                    let worker = spawn_unit_world(&w, 21, 1, 580., 510., 50.).unwrap();
                    {
                        let mut lead = w.enemies.get_mut(&worker).unwrap();
                        lead.update_building = true;
                        lead.build_plans.push(UnitBuildPlan {
                            position: SITE,
                            block: WALL,
                            config: vec![0],
                            ..Default::default()
                        });
                    }
                    let mut site = DynamicTile {
                        position: SITE,
                        team: 1,
                        block: construct_block_id(WALL),
                        stored_amount: i32::from(WALL),
                        health: 100.,
                        ..Default::default()
                    };
                    site.modifiers.site_cost_multiplier = Some(if free { 0. } else { 1. });
                    w.tiles.insert(SITE, site);
                    let (x, y) = building_world_center(SITE, WALL);
                    let x = x
                        - (crate::game::unit_types::unit_stats(kind)
                            .unwrap()
                            .build_range
                            + extra);
                    for _ in 0..phase {
                        w.next_entity_id();
                    }
                    let id = spawn_unit_world(&w, kind, 1, x, y, 0.).unwrap();
                    if stopped {
                        w.enemies
                            .get_mut(&id)
                            .unwrap()
                            .statuses
                            .push(crate::game::status::ActiveStatus::simple(3, 60.));
                    }
                    w.unit_orders.insert(id, fresh_command_order(id, 3));
                    *w.game_state.simulation_time.write() = 1001.;
                    collision::sample_motion(&w, 1.);
                    let u = w.enemies.get(&id).unwrap().clone();
                    builder::update(&w, &NOOP, &u, 3, 1.);
                    let yes = w.game_state.extras.builders.get(&id).unwrap().primary
                        == Some(BuilderLead::Unit(worker));
                    data.write_s(kind).unwrap();
                    data.write_bool(stopped).unwrap();
                    data.write_bool(free).unwrap();
                    data.write_f(extra).unwrap();
                    data.write_i(worker).unwrap();
                    data.write_i(id).unwrap();
                    let after = w.enemies.get(&id).unwrap();
                    data.write_f(after.x).unwrap();
                    data.write_f(after.y).unwrap();
                    data.write_bool(yes).unwrap();
                    accepted += usize::from(yes);
                }
            }
        }
    }
    assert_eq!(accepted, 107);
    if let Some(path) = std::env::var_os("OXIDE_BUILDER_FIXTURES") {
        std::fs::write(
            std::path::PathBuf::from(path).join("assist-range.bin"),
            data,
        )
        .unwrap();
    }
}
