//! The shooter reference can outlive its slot in Groups.unit or its tile.
use super::super::{damage::remove_body, tests::insert_wall_at_team};
use super::*;
use crate::network::{economy::payload, units::StatusContainer};

#[test]
fn missiles_keep_intent_after_owner_removal_and_track_live_passengers() {
    use crate::network::{
        buildings::placement::register, wire::persistence::tile_tests::restarted,
    };
    let (mut base, _) = test_world();
    base.floors.fill(33);
    let map = crate::engine::msav_roundtrip::save_msav_world(&base).unwrap();
    let mut bytes = Vec::new();
    let belt = (17 << 16) | 16;
    let source = (8 << 16) | 8;
    for bullet in [92, 104, 106, 186, 189, 192, 194] {
        for case in 0..7 {
            let mut w =
                crate::engine::msav_roundtrip::load_msav_world(&map, "missile-owner").unwrap();
            let tower = case >= 3;
            let mut owner = if tower {
                insert_wall_at_team(&w, source, 374, 1, 1000.);
                w.tiles.get_mut(&source).unwrap().generation = 42;
                register(&w, source, &[]);
                source
            } else {
                spawn_unit_world(&w, 45, 1, 64., 64., 0.).unwrap()
            };
            let carrier = spawn_unit_world(&w, 24, 1, 64., 64., 0.).unwrap();
            insert_wall_at_team(&w, belt, 257, 2, 45.);
            w.tiles.get_mut(&belt).unwrap().generation = 91;
            register(&w, belt, &[]);
            w.weapon_aims.insert((tower, owner), (136., 128.));
            let id = spawn_launcher_unit(
                &w,
                bullet,
                1,
                (!tower).then_some(owner),
                tower.then_some(source),
                128.,
                128.,
                90.,
            )
            .unwrap();
            w.enemies
                .get_mut(&id)
                .unwrap()
                .apply_status(crate::game::status::STATUS_DISARMED, 51.);
            bytes.write_s(bullet).unwrap();
            bytes.write_i(id).unwrap();
            bytes.write_b(case).unwrap();
            for tick in 1..=18 {
                if tick == 3 {
                    match case {
                        1 => {
                            remove_body(&w, owner).unwrap();
                            w.unregister_unit_group(owner);
                        }
                        2 => {
                            payload::pickup_nearest(&w, carrier, 80.).unwrap();
                            assert!(!w.enemies.contains_key(&owner));
                            w.weapon_aims.remove(&(false, owner));
                        }
                        6 => {
                            payload::pickup_underneath(&w, carrier, false).unwrap();
                            insert_wall_at_team(&w, source, 374, 1, 1000.);
                            w.tiles.get_mut(&source).unwrap().generation = 43;
                            register(&w, source, &[]);
                            w.weapon_aims.insert((true, source), (128., 240.));
                        }
                        3 | 4 => {
                            if case == 3 {
                                assert!(crate::network::buildings::placement::teardown_building_in_place(&w,source));
                            } else {
                                crate::network::buildings::placement::remove_building_from_world(
                                    &w, source,
                                )
                                .unwrap();
                            }
                            insert_wall_at_team(&w, source, 374, 1, 1000.);
                            w.tiles.get_mut(&source).unwrap().generation = 43;
                            register(&w, source, &[]);
                            w.weapon_aims.insert((true, source), (128., 240.));
                        }
                        _ => {}
                    }
                }
                if matches!(tick, 4 | 12 | 15) {
                    w = std::sync::Arc::new(restarted(&w, "missile-owner", &map));
                }
                if tick == 14 && matches!(case, 0 | 2 | 5 | 6) {
                    if case == 6 {
                        let oct = {
                            let mut u = w.enemies.get_mut(&carrier).unwrap();
                            (u.x, u.y) = (196., 68.);
                            u.clone()
                        };
                        assert!(payload::drop_last(&w, &oct).unwrap().dropped);
                        owner = (24 << 16) | 8;
                        assert_eq!(w.tiles.get(&owner).unwrap().generation, 42);
                    }
                    if case == 2 {
                        let oct = w.enemies.get(&carrier).unwrap().clone();
                        assert!(payload::drop_last(&w, &oct).unwrap().dropped);
                        let old = owner;
                        owner = *w.enemies.iter().find(|u| u.unit_type == 45).unwrap().key();
                        assert_ne!(old, owner);
                    }
                    w.weapon_aims.insert((tower, owner), (80., 128.));
                }
                // Hold the launch point clear of the belt to separate
                // proximity acquisition from movement and contact.
                {
                    let mut m = w.enemies.get_mut(&id).unwrap();
                    m.velocity_x = 0.;
                    m.velocity_y = 0.;
                }
                *w.game_state.simulation_time.write() = 240. + tick as f32;
                assert!(simulate_missile_units(&w, &NOOP, 1.));
                let m = w.enemies.get(&id).unwrap();
                assert_eq!(
                    m.missile_target.is_some(),
                    tick < 17 || matches!(case, 1 | 3 | 4),
                    "case={case} tick={tick} bullet={bullet}"
                );
                bytes.write_bool(m.missile_target.is_some()).unwrap();
                for f in [m.x, m.y, m.velocity_x, m.velocity_y, m.rotation] {
                    bytes.write_f(f).unwrap();
                }
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BULLET_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("missile-owner.bin"), bytes).unwrap();
    }
}
