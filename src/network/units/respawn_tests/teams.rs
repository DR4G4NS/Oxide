//! Player.team, including the BlockUnit owner's building during editor play.
use super::*;
use crate::network::{
    wire::auth::{assign_player_team, editor_team, player_team},
    world::BaseBuildingState,
};

#[test]
fn team_changes_retain_possession_and_require_editor_or_operator() {
    let mut bytes = Vec::new();
    for fixture in [-2, -1, 252, 266, 349, 350, 355, 358] {
        for mode in 0..3 {
            let mut w = authority_world();
            w.floors.fill(33);
            w.wave_rules.write().unit_cap = 30;
            w.wave_rules.write().editor = mode == 1;
            let mut actor = session(1);
            actor.name = "pilot".into();
            actor.color = -1;
            actor.x = 160.;
            actor.y = 168.;
            register_pilot(&w, &actor, 1, 35);
            if fixture == -1 {
                let id = spawn_unit_world(&w, 0, 1, actor.x, actor.y, 0.).unwrap();
                apply_unit_control(&w, &mut actor, 2, id).unwrap();
            } else if fixture > 0 {
                if fixture == 349 {
                    w.base_buildings.insert(
                        SITE,
                        BaseBuildingState {
                            position: SITE,
                            block: fixture,
                            team: 1,
                            health: 150.,
                            occupied: vec![SITE],
                            inventory: vec![(0, 7)],
                        },
                    );
                } else {
                    w.tiles.insert(
                        SITE,
                        DynamicTile {
                            position: SITE,
                            block: fixture,
                            team: 1,
                            health: 150.,
                            occupied: crate::network::buildings::block_footprint(&w, SITE, fixture)
                                .unwrap(),
                            ..Default::default()
                        },
                    );
                }
                apply_unit_control(&w, &mut actor, 1, SITE).unwrap();
            }
            let body = actor.controlled_unit;
            w.player_sessions.insert(actor.unit_id, actor.clone());
            bytes.write_s(fixture).unwrap();
            bytes.write_b(mode).unwrap();
            bytes
                .write_i(body.standard_id().unwrap_or(actor.unit_id))
                .unwrap();
            for target in [1, 2, 5, 255, 0, 1] {
                if mode == 2 {
                    assert!(assign_player_team(&w, &actor, target));
                } else {
                    assert_eq!(editor_team(&w, &actor, target), mode == 1);
                }
                let team = player_team(&w, &actor);
                assert_eq!(team, if mode == 0 { 1 } else { target });
                assert_eq!(
                    w.player_sessions
                        .get(&actor.unit_id)
                        .unwrap()
                        .controlled_unit,
                    body
                );
                if mode != 0 {
                    assert_eq!(w.player_profiles.get(&actor.uuid).unwrap().team, team);
                }
                if fixture == 349 && mode != 0 && target == 255 {
                    checkpoint(&w, mode);
                }
                let owner = match body {
                    ControlledUnit::Core => team,
                    ControlledUnit::Standard(id) => w.enemies.get(&id).unwrap().team,
                    ControlledUnit::Building(pos) => {
                        crate::network::buildings::construction::effective_building_team(&w, pos)
                    }
                };
                assert_eq!(owner, team);
                bytes.write_b(team).unwrap();
                bytes.write_b(owner).unwrap();
                let mut sync = Vec::new();
                write_player_body(&mut sync, &actor, team, 150., (actor.x, actor.y), false)
                    .unwrap();
                bytes.write_s(sync.len() as i16).unwrap();
                bytes.extend(sync);
            }
            if fixture == 349 && mode != 0 {
                let tile = w.tiles.get(&SITE).unwrap();
                assert_eq!(tile.ammo_units, 14.);
                assert_eq!(tile.health, 150.);
            }
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_RESPAWN_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("editor-teams.bin"), bytes).unwrap();
    }
}

fn checkpoint(w: &DynamicWorld, mode: u8) {
    use crate::engine::msav_roundtrip::{load_msav_world, rules_json_from_world, save_msav_world};
    use crate::network::wire::persistence::{load_tiles, persist_tiles};
    let verify = |t: &DynamicTile| {
        assert_eq!((t.team, t.block, t.health), (255, 349, 150.));
        assert_eq!(t.turret.as_ref().unwrap().magazine, [(0, 14)]);
    };
    verify(&w.tiles.get(&SITE).unwrap());
    let path = std::path::PathBuf::from(format!(
        "target/editor-team-{}-{mode}.json",
        std::process::id()
    ));
    persist_tiles(
        &path,
        &w.tiles,
        &w.game_state,
        &w.enemies,
        &w.base_buildings,
        &w.player_profiles,
        &w.building_commands,
        &w.unit_orders,
        &w.team_build_plans.read(),
        w,
        &w.logic_flags,
        &w.puddles,
        rules_json_from_world(w),
    )
    .unwrap();
    let json = load_tiles(&path, Some((w.width, w.height))).unwrap();
    verify(&json.tiles.get(&SITE).unwrap());
    std::fs::remove_file(path).unwrap();
    let save = save_msav_world(w).unwrap();
    let restored = load_msav_world(&save, "editor-switch").unwrap();
    verify(&restored.tiles.get(&SITE).unwrap());
    if let Some(dir) = std::env::var_os("OXIDE_RESPAWN_FIXTURES") {
        std::fs::write(
            std::path::Path::new(&dir).join(format!("editor-{mode}.msav")),
            save,
        )
        .unwrap();
    }
}
