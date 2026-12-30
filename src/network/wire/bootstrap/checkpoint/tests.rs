use super::*;
mod maps;
use crate::{
    engine::{
        msav_roundtrip,
        save_io::{write_msav_complete, MsavWorld},
        world_stream,
    },
    network::{
        buildings::construction::project_world,
        wire::bootstrap::{switch_match, HostMapSource},
    },
    state::game_state::GameMode,
};
use dashmap::DashMap;
use std::{fs, sync::Arc};

fn source(filters: &str) -> Vec<u8> {
    let tags = [
        ("name", "springs"),
        ("mapname", "springs"),
        ("rules", "{}"),
        ("width", "32"),
        ("height", "32"),
        ("build", "160"),
        ("genfilters", filters),
    ]
    .into_iter()
    .map(|(k, v)| (k.into(), v.into()))
    .collect();
    write_msav_complete(
        &tags,
        13,
        &MsavWorld {
            width: 32,
            height: 32,
            floors: &[33; 1024],
            overlays: &[0; 1024],
            blocks: &[0; 1024],
            team_blocks: None,
            dynamic_tiles: &DashMap::new(),
            enemy_units: &[],
            puddles: &[],
            runtime: None,
        },
    )
    .unwrap()
}

fn layers(world: &DynamicWorld) -> (Vec<i16>, Vec<i16>, Vec<i16>) {
    let map = world_stream::inspect_map(&project_world(world).unwrap().template).unwrap();
    (map.floors, map.overlays, map.blocks)
}

fn boot(save: &Path, source: &[u8]) -> DynamicWorld {
    let state = GameState::new();
    state.start_hosting("springs".into(), GameMode::Survival);
    let template =
        world_stream::replace_map_from_msav(world_stream::embedded_template(), source).unwrap();
    startup(
        &state,
        template,
        "springs".into(),
        save,
        Some(source),
        &Administration::with_file(save.with_extension("admin")),
    )
    .unwrap()
}

#[test]
fn generated_terrain_rejoins_restarts_and_restores_slots_without_rerolling() {
    let dir = std::path::PathBuf::from(format!(
        "target/filter-checkpoint-{}-{}",
        std::process::id(),
        rand::random::<u32>()
    ));
    fs::create_dir_all(&dir).unwrap();
    let save = dir.join("main.json");
    let saved_slot = dir.join("main-other.json");
    let raw = source(
        r#"[{class:scatter,block:boulder,chance:0.4},{class:ore,threshold:0.54},{class:logic,code:"setblock floor @ice 4 27 0 0\nsetblock ore @ore-lead 4 26 0 0"}]"#,
    );
    let store = WorldStore::new(boot(&save, &raw));
    let fresh = store.load();
    let first = layers(&fresh);
    assert_eq!(first.0[27 * 32 + 4], 74);
    assert_eq!(first.1[26 * 32 + 4], 168);
    assert!((280..540).contains(&first.2.iter().filter(|&&id| id == 111).count()));
    assert_eq!(layers(&fresh), first);
    let native = msav_roundtrip::save_msav_world(&fresh).unwrap();
    let resumed = msav_roundtrip::load_msav_world(&native, "springs").unwrap();
    assert_eq!(layers(&resumed), first);
    assert_eq!(*resumed.game_state.extras.terrain_seed.lock(), None);

    let peers = DashMap::new();
    let admin = Administration::with_file(save.with_extension("admin"));
    let roll = || {
        switch_match(
            &store,
            &peers,
            HostMapSource::Msav(raw.clone()),
            "springs".into(),
            Some(GameMode::Survival),
            Some(&admin),
            None,
        )
        .unwrap()
    };
    roll();
    let checkpoint = layers(&store.load());
    assert_ne!(first.2, checkpoint.2);
    assert_eq!(layers(&boot(&save, &raw)), checkpoint);
    fs::copy(&save, &saved_slot).unwrap();
    roll();
    let replacement = store.load();
    assert_ne!(layers(&replacement).2, checkpoint.2);
    assert!(slot(&store, &dir.join("missing.json"), &admin).is_err());
    assert!(Arc::ptr_eq(&replacement, &store.load()));
    slot(&store, &saved_slot, &admin).unwrap();
    assert!(!Arc::ptr_eq(&replacement, &store.load()));
    assert!(replacement.game_state.extras.save_epoch.lock().is_none());
    assert_eq!(layers(&store.load()), checkpoint);
    assert_eq!(layers(&boot(&save, &raw)), checkpoint);

    let mut legacy: serde_json::Value = serde_json::from_slice(&fs::read(&save).unwrap()).unwrap();
    legacy
        .as_object_mut()
        .unwrap()
        .remove("terrain_seed")
        .unwrap();
    fs::write(&save, serde_json::to_vec(&legacy).unwrap()).unwrap();
    let legacy = layers(&boot(&save, &raw));
    assert!(legacy.2.iter().all(|&b| b == 0));
    assert_eq!(legacy.0[27 * 32 + 4], 74);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn map_logic_interleaves_terrain_filters_and_runs_without_a_processor() {
    use serde_json::json;
    let dir = std::path::PathBuf::from(format!(
        "target/filter-logic-{}-{}",
        std::process::id(),
        rand::random::<u32>()
    ));
    fs::create_dir_all(&dir).unwrap();
    let cases = [
        json!([{"class":"logic","code":"setblock floor @ice 5 7 0 0\nsetblock ore @ore-copper 5 7 0 0\nsetblock block @copper-wall 8 8 @sharded 0"}]),
        json!([{"class":"logic","code":"op sub x @mapw 1\nop sub y @maph 1\nsetblock floor @snow x y 0 0\nsetblock ore @ore-lead x y 0 0"}]),
        json!([{"class":"logic","code":"op add n n 1\njump 4 greaterThan n 8\nsetblock ore @ore-copper n 2 0 0\nend\nstop","loop":true}]),
        json!([{"class":"logic","code":"setblock floor @ice 6 6 0 0"},{"class":"scatter","chance":1,"flooronto":"ice","block":"boulder"}]),
        json!([{"class":"scatter","chance":1,"floor":"ice"},{"class":"logic","code":"setblock floor @snow 3 3 0 0"},{"class":"clear","target":"ice","replace":"sand-floor"},{"class":"logic","code":"getblock floor f 2 2\nsetblock floor f 3 3 0 0"}]),
        json!([{"class":"logic","code":"setblock ore @spawn 7 2 0 0\nsetblock block @stone-wall 3 3 0 0"},{"class":"mirror","angle":90}]),
    ];
    for (i, recipe) in cases.iter().enumerate() {
        let raw = source(&recipe.to_string());
        let save = dir.join(format!("slot-{i}.json"));
        let store = WorldStore::new(boot(&save, &raw));
        let w = store.load();
        let expected = layers(&w);
        match i {
            0 => assert_eq!((expected.0[7 * 32 + 5], expected.1[7 * 32 + 5]), (74, 167)),
            1 => assert_eq!(expected.1[1023], 168),
            2 => assert_eq!(expected.1.iter().filter(|&&n| n == 167).count(), 8),
            3 => assert_eq!(expected.2[6 * 32 + 6], 111),
            4 => assert!(expected.0.iter().all(|&f| f == 39)),
            _ => assert_eq!(*w.enemy_spawns.read(), [(7, 2), (7, 29)]),
        }
        if let Some(root) = std::env::var_os("OXIDE_GENERATION_FIXTURES") {
            let root = std::path::Path::new(&root);
            fs::write(root.join(format!("script-{i}.msav")), &raw).unwrap();
            fs::write(
                root.join(format!("script-{i}.save")),
                msav_roundtrip::save_msav_world(&w).unwrap(),
            )
            .unwrap();
        }
        switch_match(
            &store,
            &DashMap::new(),
            HostMapSource::Msav(raw.clone()),
            "springs".into(),
            Some(GameMode::Survival),
            None,
            None,
        )
        .unwrap();
        let rejoined = boot(&save, &raw);
        assert_eq!(layers(&rejoined), expected, "{recipe}");
        assert_eq!(*rejoined.enemy_spawns.read(), *w.enemy_spawns.read());
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn only_missing_controller_tags_inherit_live_commands_on_restart() {
    use crate::network::{
        units::{fresh_command_order, spawn_unit_world},
        wire::persistence::tile_tests::checkpoint,
    };
    let source = source("[]");
    let path = std::path::PathBuf::from(format!("target/command-{}.json", std::process::id()));
    let world = boot(&path, &source);
    let mut ids = Vec::new();
    for i in 0..5 {
        let id = spawn_unit_world(&world, 0, 2, 48. + i as f32 * 16., 128., 0.).unwrap();
        ids.push(id);
        let mut order = fresh_command_order(id, 0);
        if i != 2 {
            order.target_x = Some(104.);
            if i != 3 {
                order.target_y = Some(72.);
            }
        }
        world.enemies.get_mut(&id).unwrap().authority = if i == 4 {
            UnitAuthority::Command
        } else {
            UnitAuthority::DefaultAi
        };
        world.unit_orders.insert(id, order);
    }
    let save = checkpoint(&world);
    let mut data: serde_json::Value = serde_json::from_slice(&fs::read(&save).unwrap()).unwrap();
    for enemy in data["enemies"].as_array_mut().unwrap() {
        if ids[1..4].contains(&(enemy["id"].as_i64().unwrap() as i32)) {
            enemy.as_object_mut().unwrap().remove("authority").unwrap();
        }
    }
    fs::write(&save, serde_json::to_vec(&data).unwrap()).unwrap();
    let restored = boot(&save, &source);
    fs::remove_file(save).unwrap();
    let authority = |i: usize| restored.enemies.get(&ids[i]).unwrap().authority;
    assert_eq!(
        authority(0),
        UnitAuthority::DefaultAi,
        "explicit AI with an old rally"
    );
    assert_eq!(
        authority(1),
        UnitAuthority::Command,
        "legacy active destination"
    );
    assert_eq!(authority(2), UnitAuthority::DefaultAi, "idle command");
    assert_eq!(
        authority(3),
        UnitAuthority::DefaultAi,
        "discarded partial destination"
    );
    assert_eq!(authority(4), UnitAuthority::Command);
    assert!(!restored.unit_orders.contains_key(&ids[3]));
}

#[test]
fn native_add_enforces_caps_once_but_checkpoint_restores_existing_units() {
    use crate::network::{units::spawn_unit_world, wire::persistence::tile_tests::checkpoint};
    let dir = std::path::PathBuf::from(format!(
        "target/unit-limit-{}-{}",
        std::process::id(),
        rand::random::<u32>()
    ));
    fs::create_dir_all(&dir).unwrap();
    let save = dir.join("map.json");
    let w = boot(&save, &source("[]"));
    {
        let mut rules = w.wave_rules.write();
        rules.unit_cap = 2;
        rules.unit_cap_variable = false;
    }
    for kind in [0, 15, 0, 15, 0, 15] {
        spawn_unit_world(&w, kind, 1, 128., 128., 0.).unwrap();
    }
    let initial = w.active_unit_ids();
    let native = msav_roundtrip::save_msav_world(&w).unwrap();
    let hosted = boot(&save, &native);
    let drain = |w: &DynamicWorld| {
        crate::network::combat::limits::drain_cap_deaths(w, &crate::network::outbound::NOOP)
    };
    assert_eq!(hosted.active_unit_ids(), initial);
    let pending = checkpoint(&hosted);
    let interrupted = boot(&pending, &native);
    fs::remove_file(pending).unwrap();
    for w in [&hosted, &interrupted] {
        assert_eq!(w.active_unit_ids(), initial);
        for kind in [0, 15] {
            assert_eq!(crate::network::economy::team_unit_count(w, 1, kind), 2);
        }
        w.wave_rules.write().unit_cap = 12;
        assert!(drain(w));
        assert_eq!(w.active_unit_ids(), initial[..4]);
        assert!(!drain(w));
    }
    hosted.wave_rules.write().unit_cap = 0;
    let json = checkpoint(&hosted);
    let restored = boot(&json, &native);
    assert_eq!(restored.wave_rules.read().unit_cap, 0);
    assert!(!drain(&restored));
    assert_eq!(restored.active_unit_ids(), initial[..4]);
    fs::remove_file(json).unwrap();
    let store = WorldStore::new(restored);
    let admin = Administration::with_file(save.with_extension("admin"));
    switch_match(
        &store,
        &DashMap::new(),
        HostMapSource::Msav(native),
        "springs".into(),
        None,
        Some(&admin),
        None,
    )
    .unwrap();
    assert_eq!(store.load().active_unit_ids(), initial);
    assert!(drain(&store.load()));
    assert_eq!(store.load().active_unit_ids(), initial[..4]);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn live_additions_keep_rejected_ids_and_free_slots_across_a_checkpoint() {
    use crate::network::{
        combat::limits::drain_cap_deaths, economy::team_unit_count, outbound::NOOP,
        units::spawn_enemy_units, wire::persistence::tile_tests::checkpoint,
    };
    let native = source("[]");
    let w = boot(Path::new("target/no-live-caps.json"), &native);
    {
        let mut rules = w.wave_rules.write();
        rules.unit_cap = 2;
        rules.unit_cap_variable = false;
        rules.pvp = true;
    }
    let spawn = |w: &DynamicWorld, n| {
        assert_eq!(
            spawn_enemy_units(w, &NOOP, 0, n, Some(12), Some(12)),
            n as usize
        );
    };
    spawn(&w, 4);
    let first = w.active_unit_ids();
    assert_eq!(team_unit_count(&w, 2, 0), 2);
    assert_eq!(*w.game_state.extras.pending_cap_deaths.lock(), first[2..]);
    let save = checkpoint(&w);
    let restored = boot(&save, &native);
    fs::remove_file(save).unwrap();
    for world in [&w, &restored] {
        assert_eq!(team_unit_count(world, 2, 0), 2);
        world.wave_rules.write().unit_cap = 3;
        spawn(world, 2);
        let ids = world.active_unit_ids();
        assert_eq!(team_unit_count(world, 2, 0), 3);
        assert_eq!(
            *world.game_state.extras.pending_cap_deaths.lock(),
            [first[2], first[3], ids[5]]
        );
        assert!(drain_cap_deaths(world, &NOOP));
        assert_eq!(world.active_unit_ids(), [first[0], first[1], ids[4]]);
        assert!(!drain_cap_deaths(world, &NOOP));
        assert_eq!(team_unit_count(world, 2, 0), 3);
    }
}

#[test]
fn checkpoint_and_slot_resolve_vacancies_and_legacy_ports_before_first_tick() {
    use crate::network::{
        buildings::{
            construction::{block_footprint, dynamic_at},
            router::Router,
        },
        wire::persistence::tile_tests::checkpoint,
        world::DynamicTile,
    };
    let dir = Path::new("target").join(format!("legacy-ports-{}", rand::random::<u64>()));
    fs::create_dir_all(&dir).unwrap();
    let save = dir.join("main.json");
    let raw = source("[]");
    let world = boot(&save, &raw);
    let removed = (4 << 16) | 9;
    let router = (10 << 16) | 8;
    let unloader = (11 << 16) | 9;
    let cells = block_footprint(&world, removed, 217).unwrap();
    world.tiles.insert(
        removed,
        DynamicTile {
            position: removed,
            occupied: cells.clone(),
            health: f32::MAX,
            config: vec![0],
            ..Default::default()
        },
    );
    for (p, block) in [(router, 267), (unloader + (1 << 16), 270)] {
        world.tiles.insert(
            p,
            DynamicTile {
                block,
                team: 1,
                position: p,
                occupied: block_footprint(&world, p, block).unwrap(),
                health: crate::game::content::block_health(block),
                config: vec![0],
                ..Default::default()
            },
        );
    }
    let file = checkpoint(&world);
    let check = |w: &DynamicWorld| {
        for &p in &cells {
            assert!(!w.tile_footprint.contains_key(&p));
            assert_eq!(dynamic_at(w, p).unwrap().block, 0);
            if p != removed {
                assert_eq!(
                    w.strategy
                        .indexed_deletions
                        .read()
                        .as_ref()
                        .unwrap()
                        .get(&p),
                    Some(&removed)
                );
            }
        }
        assert_eq!(dynamic_at(w, unloader).unwrap().position, router);
        for p in [router, unloader + (1 << 16)] {
            assert!(!Router::uninitialized(&w.tiles.get(&p).unwrap()));
        }
    };
    check(&boot(&file, &raw));
    let store = WorldStore::new(boot(&save, &raw));
    slot(&store, &file, &Administration::with_file(dir.join("admin"))).unwrap();
    check(&store.load());
    fs::remove_file(file).unwrap();
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn serialized_weather_and_group_slots_survive_native_and_json_startup() {
    use crate::{
        engine::save_io::network_world_entities,
        network::{
            simulation::{campaign, weather},
            wire::{
                persistence::tile_tests,
                visibility::{frames, Scope},
            },
        },
        state::launch::Flight,
    };
    let save = std::path::PathBuf::from(format!("target/groups-{}.json", std::process::id()));
    let raw = source("[]");
    let world = boot(&save, &raw);
    let fire = 12 << 16 | 9;
    let puddle = 22 << 16 | 10;
    let second = 8 << 16 | 12;
    world.puddles.create_fire(fire);
    campaign::add_launch(
        &world,
        Flight {
            id: 78_123,
            team: 1,
            at: (120., 80.),
            elapsed: 19.,
            lifetime: 120.,
            cargo: vec![(0, 35)],
            smoke_at: 0.,
        },
    );
    weather::set(&world, 0, true);
    weather::advance(&world, 12.);
    world.puddles.deposit(puddle, 0, 7.);
    world.puddles.deposit(second, 0, 6.);
    world.puddles.remove_fire(fire);
    world.puddles.create_fire(fire);
    let entities = |w: &DynamicWorld| network_world_entities(w, 1).unwrap();
    let packets = |w: &DynamicWorld| frames(w, None, Scope::All).unwrap();
    let expected = entities(&world);
    let native = msav_roundtrip::save_msav_world(&world).unwrap();
    assert_eq!(
        world_stream::msav_world_entity_bytes(&native).unwrap(),
        expected
    );
    let cold = boot(&save, &native);
    assert_eq!(
        cold.game_state.extras.weather.read().entries.len(),
        1,
        "weather lost loading native source"
    );
    assert_eq!(entities(&cold), expected);
    let resumed = tile_tests::restarted(&world, "springs", &raw);
    assert_eq!(packets(&resumed), packets(&world));
    assert_eq!(entities(&resumed), expected);
    // Restart once more after another cross-kind swap and a flight expiry.
    for w in [&world, &resumed] {
        w.puddles.remove_puddle(second);
        campaign::advance(w, 102.);
    }
    assert_eq!(entities(&resumed), entities(&world));
    let again = tile_tests::restarted(&resumed, "springs", &raw);
    assert_eq!(packets(&again), packets(&world));
    assert_eq!(entities(&again), entities(&world));
}

#[test]
fn imported_weather_cannot_alias_fresh_puddles_players_or_core_ships() {
    use crate::engine::save_io::network_world_entities;
    use crate::network::{simulation::weather, units::respawn, wire::registration::Registrations};
    let save = std::path::PathBuf::from(format!("target/imported-ids-{}.json", std::process::id()));
    let mut data = vec![];
    let mut failures = vec![];
    for id in [
        100,
        1_000_001,
        2_000_001,
        2_500_000,
        3_000_000,
        i32::MAX - 3,
    ] {
        let seed = boot(&save, &source("[]"));
        weather::set(&seed, 0, true);
        seed.game_state.extras.weather.write().entries[0].entity_id = id;
        let native = msav_roundtrip::save_msav_world(&seed).unwrap();
        let live = boot(&save, &native);
        assert_eq!(
            live.game_state.extras.weather.read().entries[0].entity_id,
            id
        );
        let before = network_world_entities(&live, 1).unwrap();
        let lease = Registrations::default().reserve(&live).unwrap();
        let player = crate::network::protocol::player_id_for_connection(lease.slot);
        let avatar = crate::network::protocol::initial_unit_for_connection(lease.slot);
        let second = respawn::next_id(&live);
        let pos = 10 << 16 | 12;
        live.puddles.deposit(pos, 0, 7.);
        live.puddles.create_fire(pos + 1);
        let puddle = live.puddles.puddles.get(&pos).unwrap().entity_id;
        let fire = live.puddles.fires.get(&(pos + 1)).unwrap().entity_id;
        weather::set(&live, 1, true);
        let storm = live.game_state.extras.weather.read().entries[1].entity_id;
        let ids = [id, player, avatar, second, puddle, fire, storm];
        if ids
            .into_iter()
            .collect::<std::collections::HashSet<_>>()
            .len()
            != ids.len()
            || ids.iter().any(|n| !(0..i32::MAX - 2).contains(n))
        {
            failures.push(ids);
            continue;
        }
        let after = network_world_entities(&live, 1).unwrap();
        for bytes in [before, after] {
            data.extend((bytes.len() as i32).to_be_bytes());
            data.extend(bytes);
        }
    }
    assert!(failures.is_empty(), "colliding IDs {failures:?}");
    if let Ok(dir) = std::env::var("OXIDE_FOG_FIXTURES") {
        fs::write(format!("{dir}/entity-ids.bin"), data).unwrap();
    }
}

mod airborne;
mod armies;
mod identity;
mod profiles;
