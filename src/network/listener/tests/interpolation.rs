use super::*;
use crate::network::{
    codec::{read_tcp_packet, Writes},
    session::input::motion_budget,
    units::{interpolation, respawn},
    wire::client_snapshot::publish_input,
};
use std::time::{Duration, Instant};

#[test]
fn remote_body_interpolation_follows_the_player_sample_and_resets_on_control() {
    let mut data = Vec::new();
    let mut shifted = 0;
    let mut distinct = 0;
    for kind in [35, 58, 0, 5] {
        let (mut w, _, _, _) = legacy_weapons_test_world();
        w.width = 136;
        w.height = 136;
        w.floors = vec![33; 136 * 136];
        w.base_blocks = vec![0; 136 * 136];
        w.base_centers = vec![false; 136 * 136];
        w.overlays = vec![0; 136 * 136];
        let mut p = player();
        (p.x, p.y, p.rotation) = (512., 512., 350.);
        let mut profile = respawn::fresh_profile(&w, 1, p.id, p.unit_id, p.uuid.clone());
        (profile.x, profile.y, profile.dead, profile.health) = (p.x, p.y, false, 150.);
        profile.core_kind = Some(35);
        w.players.insert(p.unit_id, profile);
        let body = if kind >= 35 {
            w.players.get_mut(&p.unit_id).unwrap().core_kind = Some(kind);
            p.unit_id
        } else {
            let mut unit =
                legacy_weapons_make_enemy(810, enemy_spec(kind).unwrap(), p.x, p.y, 150.);
            unit.team = 1;
            unit.rotation = p.rotation;
            unit.mech_base_rotation = Some(20.);
            p.controlled_unit = ControlledUnit::Standard(unit.id);
            w.enemies.insert(unit.id, unit);
            810
        };
        let mut now = Instant::now();
        let mut last = None;
        w.player_sessions.insert(p.unit_id, p.clone());
        interpolation::reset(&w, &p, now);
        data.write_s(kind).unwrap();
        data.write_i(body).unwrap();
        for packet in 0..96 {
            let intervals = [64, 80, 16, 0, 40, 25, 1800, 16];
            let spacing = intervals[packet as usize % 8];
            let until_next = intervals[(packet as usize + 1) % 8];
            now += Duration::from_millis(spacing);
            let elapsed = motion_budget(&mut last, now);
            assert_eq!(elapsed, if packet == 0 { 16 } else { spacing.min(1500) });
            let strict = packet % 4 < 2;
            let who = if packet % 7 == 4 { -1 } else { body };
            let mut s = snapshot_with_break(packet + 1, who, 0);
            s.plans.clear();
            s.dead = packet % 11 == 6;
            s.x = p.x
                + if packet == 0 {
                    130.
                } else if packet % 3 == 1 {
                    -4.
                } else {
                    2.
                };
            s.y = p.y + if packet % 2 == 0 { 0. } else { -0.5 };
            s.rotation = ((packet * 73 + 15) % 360) as f32;
            s.base_rotation = ((packet * 91 + 305) % 360) as f32;
            data.write_i(spacing as i32).unwrap();
            data.write_bool(strict).unwrap();
            data.write_i(who).unwrap();
            data.write_bool(s.dead).unwrap();
            for value in [s.x, s.y, s.rotation, s.base_rotation] {
                data.write_f(value).unwrap();
            }
            let before = (p.x, p.y);
            let correction =
                apply_controlled_client_snapshot(&mut p, &s, &w, strict, elapsed, Some(now));
            if packet == 0 {
                assert!(correction.is_some());
                let speed = crate::game::unit_types::unit_stats(kind).unwrap().speed;
                assert!(
                    p.x > before.0 && p.x <= before.0 + 0.016 * 60. * speed * 1.1,
                    "kind={kind} x={} speed={speed}",
                    p.x
                );
            }
            if !strict || s.dead || who != body {
                assert_eq!(before, (p.x, p.y));
            }
            {
                let mut combat = w.players.get_mut(&p.unit_id).unwrap();
                (combat.x, combat.y) = (p.x, p.y);
            }
            publish_input(&w, &mut p);
            for step in 0..5 {
                let age = until_next * step / 4;
                let (dx, dy) = if step % 2 == 1 {
                    (0.75, -0.25)
                } else {
                    (0., 0.)
                };
                data.write_i(age as i32).unwrap();
                data.write_f(dx).unwrap();
                data.write_f(dy).unwrap();
                if body == p.unit_id {
                    let mut u = w.players.get_mut(&body).unwrap();
                    u.x += dx;
                    u.y += dy;
                } else {
                    let mut u = w.enemies.get_mut(&body).unwrap();
                    u.x += dx;
                    u.y += dy;
                }
                interpolation::advance(&w, now + Duration::from_millis(age));
                p = w.player_sessions.get(&p.unit_id).unwrap().clone();
                let combat = w.players.get(&p.unit_id).unwrap().clone();
                let observation = interpolation::observed(&w, &p).unwrap();
                assert_eq!((combat.x, combat.y), (p.x, p.y));
                let base = if body == p.unit_id {
                    0.
                } else {
                    let u = w.enemies.get(&body).unwrap();
                    assert_eq!((u.x, u.y, u.rotation), (p.x, p.y, p.rotation));
                    u.mech_base_rotation.unwrap()
                };
                let framed = crate::network::wire::encode::encode_initial_entity_snapshot_in(
                    &p,
                    Some(&combat),
                    Some(&w),
                )
                .unwrap();
                let tcp = crate::network::wire::encode::frame_generated_packet(
                    crate::network::protocol::ENTITY_SNAPSHOT_PACKET_ID,
                    &framed,
                    true,
                )
                .unwrap();
                let msg = read_tcp_packet(&tcp[..]).unwrap();
                // Player.writeSync ends in its sampled position.
                let position = &msg[msg.len() - 8..];
                assert_eq!(position[..4], observation.0.to_be_bytes());
                assert_eq!(position[4..], observation.1.to_be_bytes());
                data.extend_from_slice(position);
                for v in [p.x, p.y, p.rotation, base] {
                    data.write_f(v).unwrap();
                }
                shifted += i32::from(dx != 0.);
                distinct += i32::from(observation != (p.x, p.y));
            }
            // Resetting ownership snaps to the current pose. Time spent
            // without a new packet never extends the next displacement.
            if packet % 8 == 7 {
                interpolation::reset(&w, &p, now);
                assert_eq!(interpolation::observed(&w, &p), Some((p.x, p.y)));
            }
        }
        crate::network::simulation::teams::assignment::disconnected(&w, p.id);
        assert!(w.strategy.motion.is_empty());
    }
    eprintln!("shifted={shifted} distinct={distinct}");
    assert_eq!(shifted, 768);
    assert_eq!(distinct, 916);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("interpolation.bin"), data).unwrap();
    }
}

#[test]
fn first_movement_packet_does_not_spend_world_loading_time() {
    let now = Instant::now();
    let mut previous = None;
    assert_eq!(motion_budget(&mut previous, now), 16);
    assert_eq!(motion_budget(&mut previous, now), 0);
    assert_eq!(
        motion_budget(&mut previous, now + Duration::from_millis(30)),
        30
    );
    assert_eq!(
        motion_budget(&mut previous, now + Duration::from_secs(2)),
        1500
    );
}

#[test]
fn overlapping_remote_ships_keep_contact_offsets_on_players_only() {
    let mut data = Vec::new();
    let mut displaced = 0;
    let at = Instant::now();
    for size in [2, 8, 32, 100] {
        let (mut world, _, _, _) = legacy_weapons_test_world();
        world.width = 40;
        world.height = 40;
        for (i, layer) in world
            .game_state
            .extras
            .physics
            .lock()
            .layers
            .iter_mut()
            .enumerate()
        {
            layer.rng.set_seed(7100 + i as i64);
        }
        data.write_i(size).unwrap();
        let mut players = Vec::new();
        for n in 1..=size {
            let mut p = player();
            p.id = player_id_for_connection(n);
            p.unit_id = initial_unit_for_connection(n);
            p.uuid = format!("player-{n}");
            (p.x, p.y) = (160., 160.);
            let mut state = respawn::fresh_profile(&world, 1, p.id, p.unit_id, p.uuid.clone());
            state.core_kind = Some(37);
            (state.x, state.y, state.health, state.dead) = (p.x, p.y, 220., false);
            world.players.insert(p.unit_id, state);
            world.player_sessions.insert(p.unit_id, p.clone());
            interpolation::reset(&world, &p, at);
            players.push(p);
        }
        for step in 0..384 {
            let now = at + Duration::from_millis(step * 16);
            if step % 3 == 0 {
                for p in &mut players {
                    let mut sample = snapshot_with_break(step as i32 + 1, -1, 0);
                    sample.plans.clear();
                    apply_controlled_client_snapshot(p, &sample, &world, true, 48, Some(now));
                    publish_input(&world, p);
                }
            }
            simulate_unit_collisions(&world);
            interpolation::advance(&world, now);
            for p in &players {
                let observed = interpolation::observed(&world, p).unwrap();
                let body = world.players.get(&p.unit_id).unwrap();
                assert_eq!((body.x, body.y), (160., 160.));
                displaced += usize::from(observed != (body.x, body.y));
                data.write_f(observed.0).unwrap();
                data.write_f(observed.1).unwrap();
            }
        }
    }
    eprintln!("displaced={displaced}");
    assert_eq!(displaced, 54_376);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("overlap.bin"), data).unwrap();
    }
}
