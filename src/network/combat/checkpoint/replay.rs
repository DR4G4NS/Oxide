//! Interrupt only the combat state inside a JAR trace. The complete JSON
//! startup test below also exercises the world reader and group installation.
use super::{bolts, DynamicWorld, Saved};
use crate::{
    engine::msav_roundtrip::{load_msav_world, save_msav_world},
    network::{
        buildings::driver::Load,
        combat::{
            projectiles::{spawn_unit_projectile_for_team, FLARE_BOLT},
            simulate_projectiles,
            tests::test_world,
        },
        outbound::{FrameEmit, NOOP},
        units::spawn_unit_world,
        wire::persistence::{
            load_tiles,
            tile_tests::{checkpoint, restarted},
        },
    },
};
use std::cell::RefCell;

fn snapshot(w: &DynamicWorld) -> Vec<u8> {
    let mut record = Saved::capture(&w.game_state, &w.synced_units());
    let cargo = record.capture_projectiles(w);
    serde_json::to_vec(&(record, cargo)).unwrap()
}

pub(crate) fn reload_body(world: &DynamicWorld, id: i32) {
    let original = world.enemies.get(&id).unwrap().value().clone();
    let raw = serde_json::to_vec(&original).unwrap();
    let read = serde_json::from_slice(&raw).unwrap();
    world.enemies.insert(id, read);
}

pub(crate) fn interrupt(w: &DynamicWorld) {
    let raw = snapshot(w);
    let (record, cargo): (Saved, Vec<bolts::Saved>) = serde_json::from_slice(&raw).unwrap();
    record
        .validate_world(&w.synced_units(), cargo.len())
        .unwrap();
    let extras = &w.game_state.extras;
    w.projectiles.clear();
    w.pending_projectiles.clear();
    w.weapon_aims.clear();
    extras.projectile_order.lock().clear();
    extras.rounds.lock().clear();
    extras.weapons.clear();
    extras.destruction.lock().timers = Default::default();
    extras.destruction.lock().rand.set_seed(100);
    record.restore_world(w, cargo);
    assert_eq!(snapshot(w), raw);
}

#[derive(Default)]
struct Messages(RefCell<Vec<Vec<u8>>>);

impl FrameEmit for Messages {
    fn broadcast(&self, frame: Vec<u8>) {
        self.0.borrow_mut().push(frame);
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

fn scenario() -> (std::sync::Arc<DynamicWorld>, Vec<u8>, i32) {
    let (mut base, _) = test_world();
    base.floors.fill(33);
    base.wave_rules.write().unit_cap = 100;
    let shooter = spawn_unit_world(&base, 15, 1, 64., 80., 0.).unwrap();
    let foe = spawn_unit_world(&base, 0, 2, 124., 80., 180.).unwrap();
    let native = save_msav_world(&base).unwrap();
    let w = load_msav_world(&native, "test volley").unwrap();
    w.game_state.extras.destruction.lock().rand.set_seed(199);
    for index in 0..3 {
        spawn_unit_projectile_for_team(
            &w, &NOOP, shooter, foe, None, FLARE_BOLT, 64., 80., 124., 80., 0., index, 1,
        );
    }
    let mut items = [0; 22];
    items[0] = 35;
    bolts::launch(
        &w,
        (5 << 16) | 26,
        1,
        1.,
        Load {
            target: (27 << 16) | 26,
            generation: 19,
            items,
        },
    );
    *w.game_state.simulation_time.write() = 1.;
    simulate_projectiles(&w, &NOOP, 1.);
    assert_eq!((w.projectiles.len(), w.pending_projectiles.len()), (2, 2));
    (w, native, foe)
}

#[test]
fn json_resumes_a_volley_alongside_a_driver_without_rebroadcasting_the_first_round() {
    let (w, native, foe) = scenario();
    let initial = w.enemies.get(&foe).unwrap().health;
    let mut other = restarted(&w, "volley", &native);
    assert_eq!(snapshot(&w), snapshot(&other));
    let mut emitted = 0usize;
    // There is deliberately no receiving barrel. The driver keeps the
    // cargo in flight until the full initialized lifetime elapses.
    let life = crate::game::building::driver(271).unwrap().bullet_lifetime as i32;
    for tick in 2..=life + 2 {
        if tick == 5 || tick == 22 {
            other = restarted(&other, "second volley", &native);
        }
        let trace = |world: &DynamicWorld| {
            let messages = Messages::default();
            *world.game_state.simulation_time.write() = tick as f32;
            simulate_projectiles(world, &messages, 1.);
            (
                messages.0.take(),
                snapshot(world),
                world.enemies.get(&foe).unwrap().health,
            )
        };
        let step = trace(&w);
        assert_eq!(step, trace(&other), "tick {tick}");
        if tick == 100 {
            assert_eq!(other.projectiles.len(), 1);
            let last = other.projectiles.iter().next().unwrap().value().clone();
            assert_eq!(last.bullet_id, bolts::ID);
            assert_eq!(last.remaining_ticks, (life - tick) as f32);
        }
        emitted += step
            .0
            .iter()
            .filter(|m| m[2] == crate::network::protocol::CREATE_BULLET_PACKET_ID)
            .count();
    }
    assert_eq!(emitted, 2);
    assert!(other.enemies.get(&foe).unwrap().health < initial);
    assert!(other.pending_projectiles.is_empty());
    assert!(other.projectiles.is_empty());
}

#[test]
fn reject_unknown_projectiles_duplicate_slots_and_nonphysical_bursts() {
    use serde_json::{json, Value};
    let (world, _, _) = scenario();
    let path = checkpoint(&world);
    let original: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let read = || load_tiles(&path, Some((world.width, world.height)));
    assert!(read().is_ok());
    for case in 0..10 {
        let mut changed = original.clone();
        let f = &mut changed["combat"]["flights"];
        let id = f["slots"][0][0].clone();
        match case {
            0 => f["slots"][1][0] = id,
            1 => f["pending"][0][0] = id,
            2 => f["slots"][0][1]["bullet_id"] = json!(-1),
            3 => f["slots"][0][1]["motion"]["age"] = json!(-0.5),
            4 => f["slots"][0][1]["damage_interval"] = json!(0),
            5 => f["next"] = id,
            6 => f["pending"][0][1]["remaining_ticks"] = json!(1000),
            7 => f["slots"][0][1] = Value::Null,
            8 => f["pending"][0][1]["projectile"]["bullet_id"] = json!(73),
            _ => f["slots"][0][1]["status_effect"] = json!(255),
        }
        std::fs::write(&path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert!(read().is_err(), "accepted case {case}");
    }
    std::fs::remove_file(path).unwrap();
}
