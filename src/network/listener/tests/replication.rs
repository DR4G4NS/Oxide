//! A packet boundary can move when an unrelated entity enters or leaves
//! Groups.sync. Drive the live session and environment paths together.
use super::{core_tile_at, legacy_weapons_test_world};
use crate::network::{
    buildings::puddles::PuddleSystem,
    codec::Writes,
    protocol::ENTITY_SNAPSHOT_PACKET_ID,
    session::release_player,
    simulation::{teams::assignment, weather},
    units::{
        respawn::{self, joining},
        test_session,
    },
    wire::visibility::{frames, Scope},
    world::EnemyUnit,
};
use crate::state::administration::Administration;
use std::collections::HashMap;

#[test]
fn periodic_sync_interleaves_arrivals_and_hazards_after_swapped_removals() {
    let (mut w, connections, _, _) = legacy_weapons_test_world();
    w.puddles = PuddleSystem::in_group(&w.strategy.synced, &w.next_enemy_id);
    core_tile_at(&mut w, 1, 60, 60, 339);
    let admin = Administration::new();
    let mut players = HashMap::new();
    let mut data = Vec::new();
    let mut records = 0;
    let mut packets = 0;
    // Joins, leaves, core requests, Daggers, puddles, fires, weather, freighters.
    let events = [
        (0, 9),
        (3, 1),
        (0, 7),
        (11, 12),
        (5, 2),
        (0, 5),
        (7, 3),
        (0, 8),
        (9, 0),
        (0, 2),
        (3, 4),
        (0, 4),
        (0, 6),
        (1, 7),
        (2, 9),
        (12, 12),
        (6, 2),
        (0, 11),
        (4, 1),
        (7, 6),
        (8, 3),
        (2, 5),
        (5, 2),
        (1, 9),
        (3, 7),
        (10, 0),
        (0, 12),
        (11, 4),
        (5, 8),
        (8, 6),
        (2, 4),
        (9, 0),
        (1, 8),
        (4, 4),
        (4, 7),
        (1, 6),
        (12, 4),
        (6, 8),
        (10, 0),
        (6, 2),
        (1, 4),
        (1, 5),
        (1, 2),
        (1, 11),
        (1, 12),
    ];
    for (step, (op, slot)) in events.into_iter().enumerate() {
        let pos = ((62 + slot) << 16) | 66;
        let id = 80_000 + slot;
        let key = match op {
            0 => {
                let mut p = test_session(1_000_000 + slot);
                p.name = format!("replica-{}-{slot}", "a".repeat((slot % 12) as usize));
                joining::reserve_stream(&w, &p, 1);
                joining::activate_profile(&w, &mut p).unwrap();
                assignment::confirmed(&w, p.id);
                respawn::confirm_join(&w, &p);
                w.player_sessions.insert(p.unit_id, p.clone());
                let id = p.unit_id;
                players.insert(slot, p);
                id
            }
            1 => {
                let p = players.remove(&slot).unwrap();
                release_player(&w, &connections, &admin, p.id, p.unit_id);
                p.unit_id
            }
            2 => {
                let p = players.get_mut(&slot).unwrap();
                respawn::request(&w, p).unwrap();
                p.unit_id
            }
            3 => {
                w.enemies.insert(
                    id,
                    EnemyUnit {
                        id,
                        unit_type: 0,
                        entity_class: crate::game::unit_types::unit_stats(0).unwrap().entity_class,
                        x: 400.,
                        y: 450.,
                        health: 150.,
                        team: 2,
                        status_effect: -1,
                        ..Default::default()
                    },
                );
                w.register_unit_group(id);
                id
            }
            4 => {
                w.enemies.remove(&id).unwrap();
                w.unregister_unit_group(id);
                id
            }
            5 => {
                w.puddles.deposit(pos, 0, 5.);
                w.puddles.puddles.get(&pos).unwrap().entity_id
            }
            6 => {
                let id = w.puddles.puddles.get(&pos).unwrap().entity_id;
                w.puddles.remove_puddle(pos);
                id
            }
            7 => {
                w.puddles.create_fire(pos);
                w.puddles.fires.get(&pos).unwrap().entity_id
            }
            8 => {
                let id = w.puddles.fires.get(&pos).unwrap().entity_id;
                w.puddles.remove_fire(pos);
                id
            }
            9 => {
                weather::set(&w, 0, true);
                w.game_state.extras.weather.read().entries[0].entity_id
            }
            10 => {
                let id = w.game_state.extras.weather.read().entries[0].entity_id;
                weather::advance(&w, crate::game::weather::FADE + 1.);
                id
            }
            11 => {
                let id = 90_000 + slot;
                crate::network::simulation::campaign::add_launch(
                    &w,
                    crate::state::launch::Flight {
                        id,
                        team: 1,
                        at: (320., 408.),
                        elapsed: 119.,
                        lifetime: 120.,
                        cargo: vec![(0, 4)],
                        smoke_at: 0.,
                    },
                );
                id
            }
            12 => {
                assert!(crate::network::simulation::campaign::advance(&w, 1.));
                assert!(w.game_state.extras.launches.lock().is_empty());
                90_000 + slot
            }
            _ => unreachable!(),
        };
        data.write_b(op).unwrap();
        data.write_i(slot).unwrap();
        data.write_i(key).unwrap();
        let snapshot = frames(&w, None, Scope::All).unwrap();
        packets += snapshot.len();
        data.write_i(snapshot.len() as i32).unwrap();
        for (kind, bytes) in snapshot {
            assert_eq!(kind, ENTITY_SNAPSHOT_PACKET_ID);
            records += u16::from_be_bytes([bytes[0], bytes[1]]) as usize;
            data.extend(bytes);
        }
        let live = crate::engine::save_io::network_world_entities(&w, 1).unwrap();
        data.write_i(live.len() as i32).unwrap();
        data.extend(&live);
        // Log in and read back a native save at different populations.
        if [10, 18, 28, 38].contains(&step) {
            let saved = crate::engine::msav_roundtrip::save_msav_world(&w).unwrap();
            let bytes = crate::engine::world_stream::msav_world_entity_bytes(&saved).unwrap();
            data.write_i(bytes.len() as i32).unwrap();
            data.extend(bytes);
        } else {
            data.write_i(0).unwrap();
        }
    }
    assert!(frames(&w, None, Scope::All).unwrap().is_empty());
    assert!(
        records > 300 && packets > 50,
        "{records} records {packets} packets"
    );
    if let Ok(dir) = std::env::var("OXIDE_FOG_FIXTURES") {
        std::fs::write(format!("{dir}/sync-order.bin"), data).unwrap();
    }
}
