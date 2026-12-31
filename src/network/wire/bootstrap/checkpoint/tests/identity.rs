//! A TCP registration can predate a map. The new map may come from an
//! unrelated process whose entity counter already reached a reserved ID.
use super::*;
use crate::{
    engine::save_io::network_world_entities,
    logic::LObject,
    network::{
        buildings::{
            construction::replacement::set_network_block,
            data::{BuildingData, Object},
        },
        protocol::{initial_unit_for_connection, player_id_for_connection},
        simulation::weather,
        units::spawn_unit_world,
        wire::bootstrap::resume_match,
        world::{UnitAuthority, UnitOrder, UnitOrderTarget},
    },
};

const MEMORY: i32 = (9 << 16) | 7;

fn native(w: &DynamicWorld, target: i32, storm: i32) -> (Vec<u8>, i32) {
    w.wave_rules.write().unit_cap = 100;
    let old = spawn_unit_world(w, 0, 2, 128., 128., 0.).unwrap();
    let mut victim = w.enemies.remove(&old).unwrap().1;
    w.unregister_unit_group(old);
    victim.id = target;
    w.enemies.insert(target, victim);
    w.register_unit_group(target);
    let attacker = spawn_unit_world(w, 1, 1, 104., 128., 0.).unwrap();
    w.enemies.get_mut(&attacker).unwrap().authority = UnitAuthority::Command;
    w.unit_orders.insert(
        attacker,
        UnitOrder {
            unit_id: attacker,
            target_kind: 2,
            target_id: target,
            queue: vec![UnitOrderTarget {
                kind: 2,
                id: target,
                x: 0.,
                y: 0.,
            }],
            ..Default::default()
        },
    );
    set_network_block(w, MEMORY, 435, 1);
    let slot = Object::encode(&LObject::Unit(target)).unwrap();
    w.tiles.get_mut(&MEMORY).unwrap().building_data =
        Some(Box::new(BuildingData::Memory([(1, slot)].into())));
    weather::set(w, 0, true);
    w.game_state.extras.weather.write().entries[0].entity_id = storm;
    (msav_roundtrip::save_msav_world(w).unwrap(), attacker)
}

fn check(w: &DynamicWorld, attacker: i32) -> [i32; 2] {
    let [id, other] = w.active_unit_ids().try_into().unwrap();
    assert_eq!(other, attacker);
    let orders = w.unit_orders.get(&attacker).unwrap();
    assert_eq!((orders.target_kind, orders.target_id), (2, id));
    assert_eq!(orders.queue.len(), 1);
    assert_eq!(orders.queue[0].id, id);
    drop(orders);
    let tile = w.tiles.get(&MEMORY).unwrap();
    let Some(BuildingData::Memory(memory)) = tile.building_data.as_deref() else {
        panic!("missing memory");
    };
    assert!(matches!(memory[&1].decode().unwrap(), LObject::Unit(saved) if saved == id));
    drop(tile);
    [id, w.game_state.extras.weather.read().entries[0].entity_id]
}

#[test]
fn a_registered_socket_survives_unrelated_native_entity_ids_and_their_references() {
    let dir = std::path::PathBuf::from(format!(
        "target/session-ids-{}-{}",
        std::process::id(),
        rand::random::<u32>()
    ));
    fs::create_dir_all(&dir).unwrap();
    let base = dir.join("match.json");
    let empty = source("[]");
    let mut data = vec![];
    for players in [true, false] {
        let store = WorldStore::new(boot(&base, &empty));
        let a = store.registrations.reserve(&store.load()).unwrap();
        let b = store.registrations.reserve(&store.load()).unwrap();
        let p = [
            player_id_for_connection(a.slot),
            player_id_for_connection(b.slot),
        ];
        let u = [
            initial_unit_for_connection(a.slot),
            initial_unit_for_connection(b.slot),
        ];
        let [target, storm] = if players { p } else { u };
        let original = boot(&base, &empty);
        let (bytes, attacker) = native(&original, target, storm);
        let cold = msav_roundtrip::load_msav_world(&bytes, "cold").unwrap();
        assert_eq!(check(&cold, attacker), [target, storm]);
        resume_match(&store, &DashMap::new(), bytes, "hot", None).unwrap();
        let live = store.load();
        let changed = check(&live, attacker);
        assert_ne!(changed[0], changed[1]);
        for reserved in p.into_iter().chain(u) {
            assert!(
                !live.strategy.synced.occupied(reserved),
                "live ID {reserved}"
            );
            data.extend(reserved.to_be_bytes());
        }
        let (_, source) = initial_map(&GameState::new(), &base, None)
            .unwrap()
            .unwrap();
        let restored = boot(&base, &source);
        assert_eq!(check(&restored, attacker), changed);
        // Older revisions used the configured template as the fallback.
        let mut legacy: serde_json::Value =
            serde_json::from_slice(&fs::read(&base).unwrap()).unwrap();
        legacy.as_object_mut().unwrap().remove("map_start").unwrap();
        fs::write(&base, legacy.to_string()).unwrap();
        assert!(initial_map(&GameState::new(), &base, None)
            .unwrap()
            .is_none());
        let legacy = boot(&base, &empty);
        assert_eq!(check(&legacy, attacker), changed);
        let network = network_world_entities(&live, 1).unwrap();
        data.extend((network.len() as i32).to_be_bytes());
        data.extend(network);
        fs::remove_file(&base).unwrap();
    }
    fs::remove_dir_all(dir).unwrap();
    if let Ok(dir) = std::env::var("OXIDE_FOG_FIXTURES") {
        fs::write(format!("{dir}/hot-ids.bin"), data).unwrap();
    }
}
