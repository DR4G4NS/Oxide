//! The player's numeric ID does not determine the order in which
//! carried guns draw spread and append their bullets.
use super::*;
use crate::network::{
    buildings::{payload_production::fresh_build, turret as ammo},
    units::{respawn, test_session},
    world::CarriedPayload,
};

fn add(w: &DynamicWorld, slot: i32) -> i32 {
    let mut s = test_session(70 + slot);
    let id = s.unit_id;
    let team = if slot == 3 { 2 } else { 1 };
    let mut p = respawn::fresh_profile(w, team, s.id, id, s.uuid.clone());
    p.core_kind = Some(if team == 1 { 58 + slot as i16 } else { 35 });
    p.dead = false;
    p.health = 10000.;
    p.x = if team == 1 { 96. } else { 200. };
    p.y = if team == 1 {
        88. + slot as f32 * 32.
    } else {
        120.
    };
    (s.x, s.y) = (p.x, p.y);
    if team == 1 {
        let mut gun = fresh_build(w, team, 349).unwrap();
        let CarriedPayload::Build(b) = &mut gun else {
            unreachable!()
        };
        while ammo::insert(&mut b.tile, 0) {}
        p.payloads.push(gun);
    }
    w.players.insert(id, p);
    w.player_sessions.insert(id, s);
    w.register_unit_group(id);
    id
}

#[test]
fn remote_core_guns_fire_in_the_live_unit_sequence() {
    let mut bytes = Vec::new();
    let mut samples = 0;
    let mut shots = 0;
    for editor in [false, true] {
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let w = ocean();
            w.wave_rules.write().editor = editor;
            w.wave_rules.write().unit_payload_update = true;
            bytes.write_bool(editor).unwrap();
            let mut ids = [0; 3];
            let lanes = order;
            for slot in order {
                let id = add(&w, slot);
                ids[slot as usize] = id;
                bytes.write_i(slot).unwrap();
                bytes.write_i(id).unwrap();
            }
            let target = add(&w, 3);
            bytes.write_i(target).unwrap();
            // Begin the comparison after creation of all four remote
            // bodies and all three building controllers.
            w.game_state.extras.destruction.lock().rand.set_seed(1111);
            for tick in 1..=128 {
                *w.game_state.simulation_time.write() = (240 + tick) as f32;
                frame::update(&w, &NOOP, 1.);
                for id in ids {
                    let p = w.players.get(&id).unwrap();
                    let CarriedPayload::Build(gun) = &p.payloads[0] else {
                        unreachable!()
                    };
                    let t = gun.tile.turret.as_ref().unwrap();
                    bytes.write_i(t.control.shots).unwrap();
                    bytes.write_f(t.rotation).unwrap();
                    if tick == 128 {
                        shots += t.control.shots;
                    }
                }
                bytes
                    .write_f(w.players.get(&target).unwrap().health)
                    .unwrap();
                let previous = w.game_state.extras.projectile_order.lock().clone();
                let order = crate::network::combat::flight_order::Group::ordered(&w, previous);
                assert_eq!(order.len(), w.projectiles.len());
                bytes.write_i(order.len() as i32).unwrap();
                for (index, id) in order.into_iter().enumerate() {
                    let m = w.projectiles.get(&id).unwrap().motion.unwrap();
                    if tick == 20 {
                        // All three pilots fire together. The launch
                        // lane identifies the owning hull.
                        assert!((m.y - 88. - lanes[index] as f32 * 32.).abs() < 6.);
                    }
                    for v in [m.x, m.y, m.vx, m.vy, m.age] {
                        bytes.write_f(v).unwrap();
                    }
                    samples += 1;
                }
            }
        }
    }
    assert_eq!((shots, samples), (216, 9928));
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("avatar-guns.bin"), bytes).unwrap();
    }
}
