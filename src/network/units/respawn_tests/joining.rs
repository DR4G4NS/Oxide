//! Confirm after a map download, with a moving camera, repeated/stale
//! input and core changes while there is no avatar.
use super::*;
use crate::network::{
    decoders::{BuildPlan, ClientSnapshot},
    units::respawn::joining::{activate_profile, reserve_stream, sample_before_join},
    wire::client_snapshot::client_snapshot_is_current,
    world::PlayerSelection,
};

#[test]
fn the_first_ship_uses_the_camera_and_live_cores_at_confirmation() {
    let mut rows = Vec::new();
    let (mut cases, mut sent, mut ships) = (0, 0, 0);
    for block in 339..=344 {
        for team in [1, 5] {
            for change in 0..5 {
                for samples in [0, 1, 2, 3, 4] {
                    let world = authority_world();
                    world.wave_rules.write().env = 1;
                    world.wave_rules.write().pvp = true;
                    let mut p = session(42);
                    let id = p.unit_id;
                    if change != 3 {
                        core(&world, team, MAIN, block);
                    }
                    if change == 0 || change == 1 {
                        core(&world, team, SECOND, block);
                    }
                    reserve_stream(&world, &p, team);
                    rows.write_s(block).unwrap();
                    rows.write_b(team).unwrap();
                    rows.write_b(change).unwrap();
                    rows.write_b(samples).unwrap();

                    for n in 0..usize::from(samples) {
                        let request = ClientSnapshot {
                            snapshot_id: [7, 5, 7, 8][n],
                            x: [211., 81., 70., 218.][n],
                            y: [230., 50., 71., 234.][n],
                            mouse_x: 30. + n as f32,
                            mouse_y: 80. + n as f32,
                            viewport: [123., 111., 640., 480.],
                            unit_id: -1,
                            dead: false,
                            boosting: true,
                            shooting: n != 2,
                            rotation: 100.,
                            base_rotation: 0.,
                            velocity_x: 2.,
                            velocity_y: 0.,
                            selection: PlayerSelection {
                                block: Some(216),
                                rotation: n as i32,
                                typing: n == 2,
                            },
                            building: true,
                            mining_position: None,
                            plans: vec![BuildPlan {
                                position: SITE,
                                block: 216,
                                breaking: false,
                                rotation: 0,
                                config: vec![0],
                            }],
                        };
                        if client_snapshot_is_current(&p, &request) {
                            sample_before_join(&mut p, &request);
                        }
                        assert!(world.players.is_empty() && world.player_profiles.is_empty());
                        assert!(
                            world.player_sessions.is_empty() && world.pending_builds.is_empty()
                        );
                        assert!(p.active_plans.is_empty());
                        rows.write_i(p.last_snapshot).unwrap();
                        for v in [p.x, p.y, p.mouse_x, p.mouse_y]
                            .into_iter()
                            .chain(p.viewport)
                        {
                            rows.write_f(v).unwrap();
                        }
                        rows.write_s(p.selection.block.unwrap()).unwrap();
                        rows.write_i(p.selection.rotation).unwrap();
                        for b in [p.selection.typing, p.shooting, p.boosting] {
                            rows.write_bool(b).unwrap();
                        }
                        sent += 1;
                    }
                    match change {
                        0 => {}
                        1 => {
                            unregister_team_core(&world, team, SECOND);
                        }
                        2 => {
                            unregister_team_core(&world, team, MAIN);
                        }
                        3 => core(&world, team, SECOND, block),
                        4 => core(&world, team, SECOND, 341),
                        _ => unreachable!(),
                    }
                    activate_profile(&world, &mut p).unwrap();
                    super::super::respawn::confirm_join(&world, &p);
                    world.player_sessions.insert(id, p);
                    let ship = world.players.get(&id).unwrap();
                    rows.write_bool(ship.dead).unwrap();
                    if !ship.dead {
                        rows.write_s(ship.core_kind.unwrap()).unwrap();
                        rows.write_f(ship.x).unwrap();
                        rows.write_f(ship.y).unwrap();
                        rows.write_f(ship.health).unwrap();
                        ships += 1;
                    }
                    cases += 1;
                }
            }
        }
    }
    assert_eq!((cases, sent, ships), (300, 600, 240));
    if let Some(dir) = std::env::var_os("OXIDE_RESPAWN_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("joining.bin"), rows).unwrap();
    }
}
