//! The empty tile cannot reset the build clock. A new drone can join
//! and leave the same pass without occupying a slot at the next tick.
use super::*;
use crate::network::{
    buildings::payload_production::fresh_build,
    combat::update_unit_group,
    economy::{
        payload::{flight, EMPTY_TILE},
        stored_liquid_amount,
    },
    units::{cargo::Turns, spawn_unit_world},
    world::CarriedPayload,
};

#[test]
fn a_moving_loader_keeps_progress_and_retires_its_drone_in_group_order() {
    let mut data = Vec::new();
    let mut spawns = [0; 6];
    for (mode, n) in spawns.iter_mut().enumerate() {
        let w = erekir_test_world();
        let id = spawn_unit_world(&w, 24, 1, 120., 100., 0.).unwrap();
        let hold = vec![
            fresh_build(&w, 1, 281).unwrap(),
            fresh_build(&w, 1, 410).unwrap(),
        ];
        w.enemies.get_mut(&id).unwrap().payloads = hold;
        let out = Frames::default();
        let mut last = 0;
        for tick in 1..=720 {
            let dt = if mode == 0 {
                1.
            } else {
                [1., 0.5, 2., 1.5][(tick - 1) % 4]
            };
            let enabled = mode != 3 || !(381..=450).contains(&tick);
            let on = mode != 4 || !(400..=460).contains(&tick);
            let cap = mode != 1 || !(390..=475).contains(&tick);
            let banned = mode == 2 && ((1..=120).contains(&tick) || (555..=620).contains(&tick));
            let refill = mode != 5 || !(160..=325).contains(&tick);
            for flag in [enabled, on, cap, banned, refill] {
                data.write_bool(flag).unwrap();
            }
            let x = 120. + (tick % 40) as f32 / 4.;
            data.write_f(dt).unwrap();
            data.write_f(x).unwrap();
            *w.game_state.simulation_time.write() += dt;
            {
                let mut r = w.wave_rules.write();
                r.unit_cap_variable = false;
                r.unit_cap = if cap { 1 } else { 0 };
                r.banned_units = if banned { vec![62] } else { vec![] };
                r.unit_payload_update = on;
            }
            {
                let mut oct = w.enemies.get_mut(&id).unwrap();
                oct.x = x;
                let CarriedPayload::Build(b) = &mut oct.payloads[0] else {
                    unreachable!()
                };
                b.tile.enabled = enabled;
                if refill {
                    set_liquid(&mut b.tile, 9, 10.);
                }
            }
            let mut body = None;
            let mut turns = Turns::default();
            update_unit_group(&w, &out, dt, |next| {
                let u = w.enemies.get(&next).unwrap().clone();
                if next == id {
                    flight::apply(&w, &out, &u, dt);
                } else {
                    assert_eq!(u.unit_type, 62);
                    assert_eq!(tether::position(None, &u), EMPTY_TILE);
                    assert!(body.replace(u.clone()).is_none());
                    assert!(turns.update(&w, &out, &u, dt));
                }
            });
            assert_eq!(w.enemies.len(), 1);
            assert_eq!(w.active_unit_ids(), [id]);
            let oct = w.enemies.get(&id).unwrap();
            let CarriedPayload::Build(b) = &oct.payloads[0] else {
                unreachable!()
            };
            let t = &b.tile;
            data.write_f(t.production_progress).unwrap();
            data.write_f(stored_liquid_amount(t, 9)).unwrap();
            data.write_b(t.modifiers.carried.unwrap().efficiency[0])
                .unwrap();
            data.write_bool(t.stored_amount > 0).unwrap();
            data.write_bool(body.is_some()).unwrap();
            let mut frames = out.0.borrow_mut();
            if let Some(u) = body {
                assert_eq!(t.stored_amount, u.id);
                assert_ne!(u.id, last);
                last = u.id;
                assert_eq!(frames.len(), 2);
                assert_eq!(frames[0][0], UNIT_TETHER_BLOCK_SPAWNED_PACKET_ID);
                assert_eq!(frames[0][1..5], EMPTY_TILE.to_be_bytes());
                assert_eq!(frames[0][5..], u.id.to_be_bytes());
                assert_eq!(frames[1][..2], [UNIT_DESPAWN_PACKET_ID, 2]);
                assert_eq!(frames[1][2..], u.id.to_be_bytes());
                for v in [u.x, u.y, u.rotation] {
                    data.write_f(v).unwrap();
                }
                data.write_i(u.id).unwrap();
                for msg in frames.drain(..) {
                    blob(&mut data, &msg);
                }
                *n += 1;
            }
            assert!(frames.is_empty());
        }
    }
    assert_eq!(spawns, [241, 251, 151, 267, 276, 217]);
    if let Some(dir) = std::env::var_os("OXIDE_TETHER_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("cargo-air.bin"), data).unwrap();
    }
}
