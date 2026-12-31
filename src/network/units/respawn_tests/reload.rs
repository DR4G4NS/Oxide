//! A socket surviving WorldDataBegin downloads as an unspawned player.
//! No part of this delay can elapse in the outgoing world or on the wire.
use super::*;
use crate::network::{
    decoders::ClientSnapshot,
    simulation::teams::assignment,
    units::respawn::{self, joining},
    wire::client_snapshot::client_snapshot_is_current,
    world::{PlayerSelection, SessionPlayer},
};

fn pilot() -> SessionPlayer {
    let mut player = session(73);
    player.name = "reload".into();
    player.admin = true;
    player.color = -1;
    player.last_snapshot = 21;
    player.viewport = [48., 72., 128., 160.];
    player.mouse_x = 190.;
    player.mouse_y = 210.;
    player.shooting = true;
    player.selection = PlayerSelection {
        block: Some(216),
        rotation: 3,
        typing: true,
    };
    player.carried_item = 0;
    player.carried_amount = 5;
    player
}

fn camera(id: i32) -> ClientSnapshot {
    ClientSnapshot {
        snapshot_id: id,
        unit_id: -1,
        dead: true,
        x: 219.,
        y: 222.,
        mouse_x: 250.,
        mouse_y: 290.,
        rotation: 90.,
        base_rotation: 0.,
        velocity_x: 0.,
        velocity_y: 0.,
        viewport: [0.; 4],
        shooting: true,
        boosting: true,
        building: false,
        selection: PlayerSelection {
            block: Some(217),
            rotation: 1,
            typing: true,
        },
        plans: vec![],
        mining_position: None,
    }
}

#[test]
fn a_reloaded_player_waits_for_confirmation_and_the_remaining_death_timer() {
    let mut data = Vec::new();
    let mut spawns = 0;
    let mut trials = 0;
    for block in 339..=344 {
        for team in [1, 5] {
            for elapsed in [0, 17, 59] {
                for mode in 0..4 {
                    for early in [false, true] {
                        data.write_s(block).unwrap();
                        data.write_b(team).unwrap();
                        data.write_b(elapsed).unwrap();
                        data.write_b(mode).unwrap();
                        data.write_bool(early).unwrap();
                        spawns += run(&mut data, block, team, elapsed, mode, early);
                        trials += 1;
                    }
                }
            }
        }
    }
    assert_eq!((trials, spawns), (288, 216));
    if let Some(dir) = std::env::var_os("OXIDE_RESPAWN_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("reload.bin"), data).unwrap();
    }
}

fn run(data: &mut Vec<u8>, block: i16, team: u8, elapsed: u8, mode: u8, early: bool) -> usize {
    let previous = authority_world();
    let mut p = pilot();
    register_pilot(&previous, &p, 1, 35);
    let old = p.unit_id;
    if elapsed > 0 {
        let mut profile = previous.players.get_mut(&old).unwrap();
        profile.dead = true;
        profile.health = 0.;
        profile.respawn_timer = 60. - f32::from(elapsed);
    }
    let world = authority_world();
    world.wave_rules.write().env = 1;
    if mode == 0 || mode == 2 {
        core(&world, team, MAIN, block);
        core(&world, team, SECOND, block);
    }
    joining::reserve_round(&previous, &world, &mut p, team);
    let mut p = joining::traveling(&world, p.id).unwrap();
    let empty = p.unit_id;
    assert_ne!(empty, old);
    assert_eq!((p.carried_amount, p.last_snapshot), (0, 21));
    assert_eq!(p.viewport, [48., 72., 128., 160.]);
    assert_eq!((p.x, p.y, p.mouse_x, p.mouse_y), (0., 0., 190., 210.));
    assert!(p.active_plans.is_empty());
    let mut full = Vec::new();
    write_player_body(&mut full, &p, team, 0., (p.x, p.y), true).unwrap();
    data.write_s(full.len() as i16).unwrap();
    data.extend(full);
    for id in [20, 22] {
        if early && client_snapshot_is_current(&p, &camera(id)) {
            joining::sample_camera(&mut p, &camera(id));
        }
    }
    assert!(world.players.is_empty() && world.player_sessions.is_empty());
    assert!(world.player_profiles.is_empty());
    assert!(!respawn::advance(&world, &NOOP, empty, 80.));
    joining::activate_profile(&world, &mut p).unwrap();
    assignment::confirmed(&world, p.id);
    respawn::confirm_join(&world, &p);
    world.player_sessions.insert(empty, p.clone());
    assert!(joining::traveling(&world, p.id).is_none());
    assert!(world.players.get(&empty).unwrap().dead);
    assert_eq!(p.last_snapshot, if early { 22 } else { 21 });
    data.write_i(p.last_snapshot).unwrap();
    super::joining::first_sync(&world, &p, data);
    let emitted = Spawns::default();
    for tick in 1..=90 {
        if mode == 1 && tick == 22 {
            core(&world, team, MAIN, block);
        }
        if mode == 2 && tick == 17 {
            unregister_team_core(&world, team, SECOND);
        }
        respawn::advance(&world, &emitted, empty, 1.);
        assert_eq!(world.players.len(), 1);
        assert_eq!(world.player_sessions.len(), 1);
        let state = world.players.iter().next().unwrap().clone();
        data.write_bool(state.dead).unwrap();
        data.write_f(if state.dead {
            60. - state.respawn_timer
        } else {
            0.
        })
        .unwrap();
        if !state.dead {
            assert_ne!(state.unit_id, empty);
            assert_ne!(state.unit_id, old);
            assert_eq!(state.team, team);
            let (at, owner) = emitted.0.borrow()[0];
            assert_eq!(owner, p.id);
            data.write_i(at).unwrap();
            let live = world.player_sessions.get(&state.unit_id).unwrap().clone();
            super::joining::first_sync(&world, &live, data);
            break;
        }
    }
    let count = emitted.0.borrow().len();
    assert_eq!(count, usize::from(mode != 3));
    count
}

#[test]
fn a_first_join_without_any_core_can_spawn_on_the_first_eligible_tick() {
    let world = authority_world();
    let mut p = session(9);
    joining::reserve_stream(&world, &p, 1);
    joining::activate_profile(&world, &mut p).unwrap();
    let id = p.unit_id;
    world.player_sessions.insert(id, p);
    assert!(world.players.get(&id).unwrap().dead);
    core(&world, 1, MAIN, 339);
    assert!(respawn::advance(&world, &NOOP, id, 1.));
    assert!(!world.players.iter().next().unwrap().dead);
}
