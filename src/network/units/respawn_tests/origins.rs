use super::*;
use crate::{
    engine::msav_roundtrip::{load_msav_world, save_msav_world},
    network::{
        protocol::UNIT_DESPAWN_PACKET_ID, simulation::simulate_all_unit_statuses,
        wire::persistence::tile_tests::reboot,
    },
};

#[derive(Default)]
struct Departures(RefCell<Vec<u8>>);

impl FrameEmit for Departures {
    fn broadcast(&self, frame: Vec<u8>) {
        let packet = read_packet(&frame[2..]).unwrap();
        assert_eq!(packet[0], UNIT_DESPAWN_PACKET_ID);
        assert_eq!(packet.len(), 6);
        self.0.borrow_mut().extend(packet);
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

#[test]
fn native_orphaned_avatars_despawn_but_regular_core_ship_types_resume() {
    let mut w = authority_world();
    w.floors.fill(33);
    w.wave_rules.write().env = 1;
    w.wave_rules.write().unit_cap = 8;
    let mut pilots = vec![];
    let mut others = vec![];
    for (i, kind) in [35, 36, 37, 58, 59, 60].into_iter().enumerate() {
        let x = 40. + 40. * i as f32;
        let mut p = session(200 + i as i32);
        p.x = x;
        p.y = 80.;
        p.building = false;
        register_pilot(&w, &p, 1, kind);
        pilots.push(p.unit_id);
        {
            let mut state = w.players.get_mut(&p.unit_id).unwrap();
            state.health = crate::game::unit_types::unit_stats(kind).unwrap().health;
            state.x = x;
            state.y = 80.;
        }
        w.player_sessions.insert(p.unit_id, p);
        let regular = spawn_unit_world(&w, kind, 1, x, 240., 90.).unwrap();
        others.push(regular);
    }
    let data = save_msav_world(&w).unwrap();
    let restored = load_msav_world(&data, "origins").unwrap();
    assert_eq!(restored.enemies.len(), 12);
    assert!(restored.players.is_empty());
    let after_json = reboot(&restored, "origins", &data);
    let mut replies = vec![];
    for bytes in [&data, &after_json] {
        let loaded = load_msav_world(bytes, "base").unwrap();
        for id in &pilots {
            let u = loaded.enemies.get(id).unwrap();
            assert!(u.spawned_by_core);
            assert!(!matches!(
                u.authority,
                crate::network::world::UnitAuthority::Player { .. }
            ));
        }
        let out = Departures::default();
        let initial = loaded.game_state.game_stats.read().enemy_units_destroyed;
        assert!(simulate_all_unit_statuses(&loaded, &out, 1.));
        simulate_all_unit_statuses(&loaded, &out, 1.);
        assert_eq!(loaded.active_unit_ids(), others);
        assert!(loaded.enemies.iter().all(|u| !u.spawned_by_core));
        assert_eq!(
            initial,
            loaded.game_state.game_stats.read().enemy_units_destroyed
        );
        let now = out.0.into_inner();
        assert_eq!(now.len(), 36);
        if replies.is_empty() {
            replies = now;
        } else {
            assert_eq!(now, replies);
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_ORIGIN_FIXTURES") {
        let root = std::path::Path::new(&dir);
        std::fs::write(root.join("origins.msav"), data).unwrap();
        std::fs::write(root.join("origins-json.msav"), after_json).unwrap();
        std::fs::write(root.join("despawns.bin"), replies).unwrap();
    }
}
