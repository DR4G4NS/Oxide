//! Build masks from real actors and buildings, then let the target JAR
//! rasterize the same sources and consume the entire static fog chunk.
use super::{builder_tests::builder_world, wave_tests::place};
use crate::{
    game::{
        fog::{self, Fog},
        turrets::ammunition,
    },
    network::{
        buildings::{construction::work, data::BuildingData, turret},
        codec::Writes,
        economy::simulate_radars,
        fog as vision,
        world::{DynamicWorld, EnemyUnit, UnitBuildPlan},
    },
};
use std::collections::HashMap;

fn landscape() -> DynamicWorld {
    let w = builder_world();
    {
        let mut rules = w.wave_rules.write();
        rules.fog = true;
        rules.static_fog = true;
        rules.waves_enabled = false;
        rules.enemy_core_build_radius = 0.;
    }
    w
}

fn views(w: &DynamicWorld, data: &mut Vec<u8>) {
    let view = w.strategy.fog.read();
    let mut bits = 0u8;
    for i in 0..144 * 144 {
        let (x, y) = (i % 144, i / 144);
        if view.visible(1, x as f32 * 8., y as f32 * 8.) {
            bits |= 1 << (i % 8);
        }
        if i % 8 == 7 {
            data.push(bits);
            bits = 0;
        }
    }
    let bytes = view.encode().unwrap();
    let decoded = Fog::decode(&bytes, 144, 144).unwrap();
    assert_eq!(decoded.encode().unwrap(), bytes);
    data.write_i(bytes.len() as i32).unwrap();
    data.extend(bytes);
}

#[test]
fn fog_sources_reveal_exact_disks_at_edges_and_keep_moved_unit_history() {
    let mut data = Vec::new();
    let mut cases = 0;
    let mut maps = 0;
    for id in 0..70 {
        let w = landscape();
        data.write_b(0).unwrap();
        data.write_s(id).unwrap();
        for (x, y) in [(32.5, 39.5), (72., 74.), (139., 13.), (7., 140.)] {
            let unit = EnemyUnit {
                id: 701,
                team: 1,
                x: x * 8.,
                y: y * 8.,
                health: 100.,
                unit_type: id,
                ..Default::default()
            };
            w.enemies.insert(unit.id, unit);
            vision::update(&w, 3.);
            views(&w, &mut data);
            maps += 1;
        }
        cases += 1;
    }
    for block in 1..447 {
        if fog::block(block).radius <= 0. {
            continue;
        }
        let mut loads = vec![(-1, -1, false)];
        for a in ammunition(block) {
            if a.item >= 0 || a.liquid >= 0 {
                loads.push((a.item, a.liquid, false));
                if a.liquid >= 0
                    && crate::game::turrets::turret(block).is_some_and(|s| s.continuous)
                {
                    loads.push((a.item, a.liquid, true));
                }
            }
        }
        for (item, liquid, active) in loads {
            let w = landscape();
            let center = (71 << 16) | 72;
            place(&w, center, block, 1);
            {
                let mut t = w.tiles.get_mut(&center).unwrap();
                if item >= 0 {
                    for _ in 0..32 {
                        if !turret::insert(&mut t, item) {
                            break;
                        }
                    }
                } else if liquid >= 0 {
                    t.stored_liquid = liquid;
                    t.liquid_amount = 10.;
                    t.liquid_inventory = vec![(liquid, 10.)];
                    if active {
                        turret::ensure(&mut t, crate::game::turrets::turret(block).unwrap())
                            .control
                            .active = true;
                    }
                }
            }
            data.write_b(if active { 3 } else { 1 }).unwrap();
            data.write_s(block).unwrap();
            data.write_s(item).unwrap();
            data.write_s(liquid).unwrap();
            vision::update(&w, 3.);
            views(&w, &mut data);
            maps += 1;
            cases += 1;
        }
    }
    let w = landscape();
    let at = (75 << 16) | 72;
    place(&w, at, 251, 1);
    data.write_b(2).unwrap();
    for tick in 1..=1200 {
        let power = match tick {
            1..=120 | 623..=691 => 0.,
            121..=200 | 760..=831 => 0.5,
            _ => 1.,
        };
        simulate_radars(&w, 1., &HashMap::from([(at, power)]));
        let radar = w.tiles.get(&at).unwrap();
        let Some(BuildingData::Radar { power, announced }) = radar.building_data.as_deref() else {
            panic!("missing radar power")
        };
        data.write_f(radar.production_progress).unwrap();
        data.write_f(*power).unwrap();
        data.write_f(*announced).unwrap();
        drop(radar);
        vision::update(&w, 1.);
    }
    eprintln!("fog cases={cases} maps={maps}");
    assert_eq!((cases, maps), (185, 395));
    if let Ok(dir) = std::env::var("OXIDE_FOG_FIXTURES") {
        std::fs::write(format!("{dir}/fog.bin"), data).unwrap();
    }
}

#[test]
fn fog_discovery_controls_the_entire_footprint_and_survives_loss_of_sight() {
    let w = landscape();
    let user = EnemyUnit {
        id: 11,
        team: 1,
        x: 60. * 8.,
        y: 60. * 8.,
        health: 100.,
        unit_type: 0,
        ..Default::default()
    };
    w.enemies.insert(11, user);
    let plan = |x| UnitBuildPlan {
        position: (x << 16) | 60,
        block: 217,
        ..Default::default()
    };
    assert!(!work::valid(&w, 1, &plan(79)));
    assert!(vision::update(&w, 1.));
    assert!(work::valid(&w, 1, &plan(80)));
    assert!(!work::valid(&w, 1, &plan(81)));
    assert!(!work::valid(&w, 2, &plan(80)));
    w.enemies.get_mut(&11).unwrap().x = 100.;
    vision::update(&w, 1.);
    assert!(w.strategy.fog.read().visible(1, 480., 480.));
    vision::update(&w, 2.);
    {
        let view = w.strategy.fog.read();
        assert!(!view.visible(1, 480., 480.));
        assert!(view.discovered(1, 60, 60));
        assert!(!view.discovered(2, 60, 60));
    }
    assert!(work::valid(&w, 1, &plan(80)));
    w.wave_rules.write().waves_enabled = true;
    assert!(work::valid(&w, 2, &plan(83)));
    w.wave_rules.write().pvp = true;
    assert!(!work::valid(&w, 2, &plan(83)));
    w.wave_rules.write().static_fog = false;
    assert!(work::valid(&w, 2, &plan(83)));
}

#[test]
fn fog_chunk_rejects_bad_dimensions_duplicate_teams_zero_overlong_and_truncated_runs() {
    let sample = [1, 0, 2, 0, 2, 1, 0x82, 2];
    let view = Fog::decode(&sample, 2, 2).unwrap();
    assert!(view.discovered(1, 1, 0));
    assert!(!view.discovered(1, 0, 1));
    for i in 0..sample.len() {
        assert!(Fog::decode(&sample[..i], 2, 2).is_err());
    }
    assert!(Fog::decode(&sample, 1, 4).is_err());
    for bytes in [
        &[1, 0, 2, 0, 2, 1, 0, 4][..],
        &[1, 0, 2, 0, 2, 1, 129, 4],
        &[1, 0, 2, 0, 2, 1, 4, 1],
        &[2, 0, 2, 0, 2, 1, 4, 1, 4],
    ] {
        assert!(Fog::decode(bytes, 2, 2).is_err());
    }
}

#[test]
fn fog_exploration_survives_a_checkpoint_msav_and_late_join_without_the_scout() {
    use crate::engine::{msav_roundtrip, world_stream};
    use crate::network::{
        buildings::construction::network_template_with_plans,
        wire::persistence::{load_tiles, persist_tiles},
    };
    let w = landscape();
    w.wave_rules.write().pvp = true;
    for (id, team, x) in [(801, 1, 26), (802, 2, 109)] {
        w.enemies.insert(
            id,
            EnemyUnit {
                id,
                team,
                x: (x * 8) as f32,
                y: 72. * 8.,
                unit_type: 0,
                health: 100.,
                ..Default::default()
            },
        );
    }
    vision::update(&w, 3.);
    w.enemies.clear();
    vision::update(&w, 3.);
    let verify = |f: &Fog| {
        for (team, x, other) in [(1, 26, 109), (2, 109, 26)] {
            assert!(f.discovered(team, x, 72));
            assert!(!f.discovered(team, other, 72));
            assert!(!f.visible(team, x as f32 * 8., 72. * 8.));
        }
    };
    verify(&w.strategy.fog.read());
    let path = std::env::temp_dir().join(format!("oxide-exploration-{}.json", std::process::id()));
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
        &w,
        &w.logic_flags,
        &w.puddles,
        msav_roundtrip::rules_json_from_world(&w),
    )
    .unwrap();
    let mut checkpoint = load_tiles(&path, Some((144, 144))).unwrap();
    verify(checkpoint.static_fog.as_ref().unwrap());
    let mut json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    json["static_fog"] = serde_json::json!([1, 0, 144, 0, 144, 1, 0]);
    std::fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
    assert!(load_tiles(&path, Some((144, 144))).is_err());
    json.as_object_mut().unwrap().remove("static_fog");
    std::fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
    assert!(load_tiles(&path, Some((144, 144)))
        .unwrap()
        .static_fog
        .is_none());
    std::fs::remove_file(path).unwrap();
    *w.strategy.fog.write() = checkpoint.static_fog.take().unwrap();
    let saved = msav_roundtrip::save_msav_world(&w).unwrap();
    let loaded = msav_roundtrip::load_msav_world(&saved, "exploration").unwrap();
    assert!(loaded.wave_rules.read().fog && loaded.wave_rules.read().static_fog);
    verify(&loaded.strategy.fog.read());
    let template = network_template_with_plans(&loaded).unwrap();
    let personal = world_stream::personalize_current_with_state_mode(
        &template,
        1_000_001,
        "Cartographer",
        -1,
        (160., 160.),
        1,
        50.,
        60.,
    )
    .unwrap();
    let custom = world_stream::inspect_custom_chunks(&personal).unwrap();
    verify(&world_stream::exploration::load(&custom, 144, 144).unwrap());
    let foreign = [0, 0, 0, 1, 0, 3, b'x', b'y', b'z', 0, 0, 0, 2, 3, 4];
    let appended = world_stream::exploration::replace(
        &foreign,
        Some(&loaded.strategy.fog.read().encode().unwrap()),
    )
    .unwrap();
    let stripped = world_stream::exploration::replace(&appended, None).unwrap();
    assert_eq!(stripped, foreign);
    if let Ok(dir) = std::env::var("OXIDE_FOG_FIXTURES") {
        std::fs::write(format!("{dir}/scouts.msav"), saved).unwrap();
        std::fs::write(format!("{dir}/scouts.net"), personal).unwrap();
    }
}

#[test]
fn world_transfer_contains_visible_units_hazards_and_weather_before_the_first_snapshot() {
    use crate::{
        engine::world_stream::{self, StreamPlayer},
        game::unit_types::unit_stats,
        network::{
            buildings::construction::project_world,
            world::{CarriedPayload, PlayerCombatState},
        },
        state::weather::WeatherEntry,
    };
    let mut w = landscape();
    w.network_template = std::sync::Arc::new(world_stream::embedded_map_template().unwrap());
    w.wave_rules.write().pvp = true;
    let body = |id, kind, team, x| EnemyUnit {
        id,
        team,
        x: x as f32 * 8.,
        y: 72. * 8.,
        unit_type: kind,
        entity_class: unit_stats(kind).unwrap().entity_class,
        health: 61.,
        shield: 13.,
        flag: 7.5,
        rotation: 65.,
        ..Default::default()
    };
    for (id, team, x) in [(801, 1, 26), (802, 2, 109), (803, 2, 110)] {
        w.enemies.insert(id, body(id, 0, team, x));
        w.register_unit_group(id);
    }
    w.game_state
        .extras
        .logic_controls
        .entry(803)
        .or_default()
        .shooting = true;
    let mut ship = super::authority_tests::session(17);
    ship.x = 26. * 8.;
    ship.y = 72. * 8.;
    ship.carried_item = 0;
    ship.carried_amount = 9;
    ship.boosting = true;
    ship.last_command = Some(4);
    ship.mouse_x = 87.5;
    ship.mouse_y = 66.;
    ship.selection.block = Some(216);
    ship.selection.rotation = 3;
    ship.selection.typing = true;
    w.players.insert(
        ship.unit_id,
        PlayerCombatState {
            player_id: ship.id,
            unit_id: ship.unit_id,
            uuid: ship.uuid.clone(),
            team: 1,
            core_kind: Some(58),
            flag: 32.,
            x: ship.x,
            y: ship.y,
            health: 100.,
            shield: 1.,
            dead: false,
            respawn_timer: 0.,
            status_effect: -1,
            status_duration: 0.,
            statuses: vec![],
            payloads: vec![CarriedPayload::Unit(body(850, 0, 1, 26))],
        },
    );
    w.player_sessions.insert(ship.unit_id, ship);
    assert!(w.puddles.deposit((10 << 16) | 10, 0, 30.));
    w.puddles.create_fire((17 << 16) | 18);
    w.game_state
        .extras
        .weather
        .write()
        .entries
        .push(WeatherEntry {
            entity_id: 901,
            weather_id: 0,
            intensity: 0.75,
            remaining: 300.,
            opacity: 0.4,
            effect_time: 27.,
            wind: (0.8, 0.6),
            position: (100., 150.),
        });
    vision::update(&w, 3.);
    let send = |team: u8, file: &str, expected: &[i32]| {
        let template = project_world(&w).unwrap().template;
        let bytes = world_stream::personalize_for_session(
            &template,
            StreamPlayer {
                id: if file == "join-pilot" { 17 } else { 1_000_001 },
                name: "Explorer",
                team,
                admin: false,
                color: 0,
                position: Some((20., 50.)),
            },
            (11, 77., 913.),
            (12, 34),
            Some(&w),
        )
        .unwrap();
        let ids = world_stream::transferred_entities(&bytes).unwrap();
        assert_eq!(ids.len(), expected.len() + 3, "{file} {ids:?}");
        assert_eq!(ids[2], 901);
        assert_eq!(&ids[3..], expected, "{file}");
        if let Ok(dir) = std::env::var("OXIDE_FOG_FIXTURES") {
            std::fs::write(format!("{dir}/{file}.net"), bytes).unwrap();
        }
    };
    send(1, "join-blue", &[801, 2_500_017]);
    send(2, "join-red", &[802, 803]);
    w.player_sessions.get_mut(&2_500_017).unwrap().shooting = true;
    // Only incremental sync exposes an out-of-view shooter.
    send(2, "join-shot", &[802, 803]);
    send(1, "join-pilot", &[801, 2_500_017]);
    w.wave_rules.write().fog = false;
    let mut all = vec![801, 802, 803];
    for kind in 0..70 {
        let id = 1000 + i32::from(kind);
        w.enemies.insert(id, body(id, kind, 1, 65));
        w.register_unit_group(id);
        if !matches!(kind, 61 | 69) {
            all.push(id);
        }
    }
    all.push(2_500_017);
    send(1, "join-all", &all);
}
