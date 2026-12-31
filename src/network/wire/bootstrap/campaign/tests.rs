use super::*;
use crate::{
    compat_target::SimulationVersion,
    network::{
        economy::items_for_team,
        outbound::NOOP,
        simulation::outcome,
        wire::{
            bootstrap::{fresh_world_from_template, host_map},
            persistence::load_tiles,
        },
    },
    state::{game_state::GameState, CampaignCommand},
};
use std::sync::Arc;

pub(super) fn initial(save: PathBuf, simulation_version: SimulationVersion) -> WorldStore {
    let state = GameState {
        simulation_version,
        ..GameState::new()
    };
    let map = crate::engine::world_stream::embedded_map_template().unwrap();
    WorldStore::new(fresh_world_from_template(&state, map, "maze".into(), save).unwrap())
}

#[test]
fn campaign_play_preserves_sector_state_and_rejects_bad_transitions() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let dir = PathBuf::from(format!(
            "target/sector-cycle-{}-{}",
            std::process::id(),
            version.name()
        ));
        fs::create_dir_all(&dir).unwrap();
        let save = dir.join("world.json");
        let store = initial(save.clone(), version);
        let clients = DashMap::new();
        let first = store.load();
        assert!(play(&store, &clients, "frozenForest", None).is_err());
        assert!(Arc::ptr_eq(&first, &store.load()));
        play(&store, &clients, "groundZero", None).unwrap();
        let world = store.load();
        assert_eq!(world.game_state.simulation_version, version);
        assert_eq!(world.wave_rules.read().win_wave, 10);
        let (id, original) = restart(&save).unwrap().unwrap();
        assert_eq!(id, "serpulo-170");
        let original_bytes = fs::read(&original).unwrap();
        let slot = dir.join("before.json");
        fs::copy(&save, &slot).unwrap();
        assert!(play(&store, &clients, "groundZero", None).is_err());
        assert!(play(&store, &clients, "frozenForest", None).is_err());

        let research = |w: &DynamicWorld, name: &str| {
            progress::command(w, &NOOP, CampaignCommand::Research(name.into())).unwrap()
        };
        use crate::network::buildings::construction::sites::unlocked;
        assert!(!unlocked(&world, 1, 266));
        assert!(unlocked(&world, 2, 266)); // active wave team
        world.game_state.core_items.write()[0] = 380;
        for tech in ["conveyor", "junction", "router"] {
            assert!(research(&world, tech).contains("finished=true"));
        }
        assert_eq!(items_for_team(&world, 1)[0], 175);
        assert!(unlocked(&world, 1, 266));
        assert!(!unlocked(&world, 1, 218));
        assert!(world
            .wave_rules
            .read()
            .details
            .researched
            .contains(&"router".to_owned()));
        world.game_state.wave.store(10, Ordering::Relaxed);
        outcome::check(&world, &NOOP, Some(0));
        let captured = progress::snapshot(&world);
        assert!(captured.bases[&id].captured());
        assert_eq!(captured.bases[&id].captures, 1);
        assert!(captured.has("frozenForest"));
        world.logic_flags.insert("survived".into(), 1.);
        crate::network::simulation::objectives::set_flag(&world, "survived", true);
        play(&store, &clients, "frozenForest", None).unwrap();
        let second = store.load();
        let progress = progress::snapshot(&second);
        let old_archive = base_path(&save, &id, &progress.bases[&id]).unwrap();
        assert_ne!(original, old_archive);
        assert_eq!(restart(&slot).unwrap().unwrap().1, original);
        assert_eq!(fs::read(&original).unwrap(), original_bytes);
        assert_eq!(restart(&save).unwrap().unwrap().0, "serpulo-64");
        assert_eq!(second.wave_rules.read().win_wave, 15);
        assert!(unlocked(&second, 1, 266));
        let loaded = load_tiles(&save, Some((second.width, second.height))).unwrap();
        assert_eq!(loaded.campaign, progress);
        assert!(!second
            .wave_rules
            .read()
            .objective_flags
            .contains("survived"));

        // The other sector pays first. Its original MSAV must not refund
        // that cost when revisiting or restoring an old named slot.
        assert!(research(&second, "duo").contains("finished=true"));
        let balance = progress::snapshot(&second).bases[&id].items[0];
        assert!(balance < 175);
        let renamed = old_archive.with_extension("hidden");
        fs::rename(&old_archive, &renamed).unwrap();
        assert!(play(&store, &clients, "groundZero", None).is_err());
        assert!(Arc::ptr_eq(&second, &store.load()));
        let wrong = restart(&save).unwrap().unwrap().1;
        fs::copy(&wrong, &old_archive).unwrap();
        assert!(play(&store, &clients, "groundZero", None).is_err());
        assert!(Arc::ptr_eq(&second, &store.load()));
        fs::remove_file(&old_archive).unwrap();
        fs::rename(&renamed, &old_archive).unwrap();
        play(&store, &clients, "serpulo-170", None).unwrap();
        let back = store.load();
        assert_eq!(items_for_team(&back, 1)[0], balance);
        assert!(back.wave_rules.read().objective_flags.contains("survived"));
        assert!(back
            .wave_rules
            .read()
            .details
            .researched
            .contains(&"duo".to_owned()));
        assert_eq!(back.game_state.wave.load(Ordering::Relaxed), 10);
        assert!(!back.wave_rules.read().waves_enabled);
        host_map(&store, &clients, "maze", "survival", None).unwrap();
        assert!(restart(&save).unwrap().is_none());
        let normal = store.load();
        assert!(!progress::managed(&normal));
        assert!(normal.wave_rules.read().details.sector.is_none());
        play(&store, &clients, "groundZero", None).unwrap();
        assert_eq!(items_for_team(&store.load(), 1)[0], balance);
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn startup_reseeds_sector_rates_while_named_slots_retain_the_partial_window() {
    use crate::{
        engine::world_stream,
        network::wire::bootstrap::checkpoint,
        state::{administration::Administration, campaign::shipping::Request},
    };
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let dir = PathBuf::from(format!(
            "target/freight-{}-{}",
            version.name(),
            rand::random::<u32>()
        ));
        fs::create_dir_all(&dir).unwrap();
        let save = dir.join("world.json");
        let admin = Administration::with_file(dir.join("admin.json"));
        let store = initial(save.clone(), version);
        play(&store, &DashMap::new(), "groundZero", None).unwrap();
        let (id, archive) = restart(&save).unwrap().unwrap();
        let mut progress = load_tiles(&save, None).unwrap().campaign;
        // A later supplier exhausts its stock after the active table
        // refresh. Only the named slot should retain this final interval.
        let mut donor = crate::state::campaign::Base {
            archive: Some(200),
            has_core: true,
            capacity: 155,
            destination: Some(id.clone()),
            ..Default::default()
        };
        donor.items[0] = 100;
        donor.freight.source(0, -2., 2.);
        progress.bases.insert("serpulo-200".into(), donor);
        progress.legacy_pads = true;
        assert_eq!(progress.imports()[0], 2.);
        progress.turn_time = crate::state::campaign::shipping::TURN - 1.;
        assert!(progress.advance(1.).1);
        assert_eq!(progress.bases["serpulo-200"].freight.rates(0)[2], 0.);
        assert_eq!(progress.imports()[0], 2.);
        let f = progress.freight().unwrap();
        f.source(0, 2., 1.);
        f.produce(0, 72);
        f.waiting.push(Request {
            pos: 3,
            generation: 5,
            item: 0,
            retired_priority: None,
            carried: None,
        });
        f.timers[0] = 0.625;
        let mut json: serde_json::Value =
            serde_json::from_slice(&fs::read(&save).unwrap()).unwrap();
        json["campaign"] = serde_json::to_value(&progress).unwrap();
        let slot = dir.join("other.json");
        fs::write(&slot, serde_json::to_vec(&json).unwrap()).unwrap();
        // A named checkpoint must carry the ledger and partial window back
        // from another sector with a different planet and dimensions.
        // Unit tests run without an installed Mindustry JAR.
        play(&store, &DashMap::new(), "onset", Some("frontier")).unwrap();
        assert_ne!(
            store.load().width,
            crate::engine::SaveIO::read_meta(fs::File::open(&archive).unwrap())
                .unwrap()
                .width as i32
        );
        assert_ne!(*store.load().game_state.map_name.read(), id);
        checkpoint::slot(&store, &slot, &admin).unwrap();
        let resumed = store.load();
        assert_eq!(*resumed.game_state.map_name.read(), id);
        assert_eq!(*resumed.game_state.extras.campaign.lock(), progress);
        assert_eq!(resumed.game_state.extras.campaign.lock().imports()[0], 2.);
        let source = fs::read(archive).unwrap();
        let template =
            world_stream::replace_map_from_msav(world_stream::embedded_template(), &source)
                .unwrap();
        let cold = checkpoint::startup(
            &resumed.game_state,
            template,
            id.clone(),
            &save,
            Some(&source),
            &admin,
        )
        .unwrap();
        let mut restarted = cold.game_state.extras.campaign.lock();
        assert_eq!(restarted.imports()[0], 0.);
        let f = restarted.freight().unwrap();
        assert_eq!(f.timers[0], 0.625);
        assert!(f.waiting.is_empty());
        assert_eq!(f.production_delta(0), 0);
        assert_eq!(f.rates(0), [2., 3., 0., 0.]);
        for _ in 0..61 {
            restarted.advance(1.);
        }
        assert_eq!(
            restarted.bases[&id].freight.rates(0),
            [118. / 60., 177. / 60., 0., 0.]
        );
        drop(restarted);
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn saved_pad_credits_departure_and_again_on_expiry_only_after_live_unload() {
    use crate::state::launch::Flight;
    const GROUND: &str = "serpulo-170";
    const FOREST: &str = "serpulo-64";
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let dir = PathBuf::from(format!(
            "target/sector-pod-{}-{}",
            std::process::id(),
            version.name()
        ));
        fs::create_dir_all(&dir).unwrap();
        let save = dir.join("world.json");
        let store = initial(save.clone(), version);
        let clients = DashMap::new();
        play(&store, &clients, GROUND, None).unwrap();
        let ground = store.load();
        ground.game_state.core_items.write()[0] = 380;
        for name in ["conveyor", "junction", "router"] {
            progress::command(&ground, &NOOP, CampaignCommand::Research(name.into())).unwrap();
        }
        ground.game_state.wave.store(10, Ordering::Relaxed);
        outcome::check(&ground, &NOOP, Some(0));
        ground.game_state.core_items.write()[1] = 20;
        play(&store, &clients, FOREST, None).unwrap();
        let forest = store.load();
        {
            let mut account = forest.game_state.extras.campaign.lock();
            account.legacy_pads = true;
            account.set_destination(FOREST, GROUND).unwrap();
        }
        let flight = Flight {
            id: 600000,
            team: 1,
            at: (48., 64.),
            elapsed: 117.,
            lifetime: 120.,
            cargo: vec![(1, 45)],
            smoke_at: 0.,
        };
        forest
            .game_state
            .extras
            .launches
            .lock()
            .push(flight.clone());
        // Reject a bad transition before settling cargo on the candidate.
        assert!(play(&store, &clients, FOREST, None).is_err());
        assert_eq!(progress::snapshot(&forest).bases[GROUND].items[1], 20);
        play(&store, &clients, GROUND, None).unwrap();
        assert_eq!(items_for_team(&store.load(), 1)[1], 65);
        assert!(store.load().game_state.extras.launches.lock().is_empty());
        play(&store, &clients, FOREST, None).unwrap();
        let resumed = store.load();
        assert_eq!(*resumed.game_state.extras.launches.lock(), vec![flight]);
        let loaded = load_tiles(&save, Some((resumed.width, resumed.height))).unwrap();
        assert_eq!(loaded.launches, *resumed.game_state.extras.launches.lock());
        for expected in [65, 65, 110, 110] {
            progress::advance(&resumed, 1.);
            assert_eq!(
                progress::snapshot(&resumed).bases[GROUND].items[1],
                expected
            );
        }
        assert!(resumed.game_state.extras.launches.lock().is_empty());
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn invaded_archive_must_be_defended_again_before_it_can_pay_for_research() {
    const SECTOR: &str = "serpulo-0";
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let dir = PathBuf::from(format!(
            "target/sector-defense-{}-{}",
            std::process::id(),
            version.name()
        ));
        fs::create_dir_all(&dir).unwrap();
        let save = dir.join("world.json");
        let store = initial(save.clone(), version);
        let clients = DashMap::new();
        play(&store, &clients, SECTOR, Some("groundZero")).unwrap();
        let w = store.load();
        progress::command(
            &w,
            &NOOP,
            CampaignCommand::Rule {
                key: "sectorInvasion".into(),
                value: "true".into(),
            },
        )
        .unwrap();
        {
            let mut r = w.wave_rules.write();
            r.win_wave = 10;
            r.waves_enabled = true;
        }
        w.game_state.wave.store(10, Ordering::Relaxed);
        outcome::check(&w, &NOOP, Some(0));
        let first = progress::snapshot(&w);
        assert!(first.bases[SECTOR].captured());
        assert!(first.bases[SECTOR].has_spawns);
        assert_eq!(first.bases[SECTOR].captures, 1);
        play(&store, &clients, "groundZero", None).unwrap();
        let other = store.load();
        other
            .game_state
            .extras
            .destruction
            .lock()
            .rand
            .set_seed(90112);
        for turn in 1..=1000 {
            other.game_state.extras.campaign.lock().turn_time = 7199.;
            progress::advance(&other, 1.);
            if other.game_state.extras.campaign.lock().bases[SECTOR].invaded {
                assert!(turn > 10);
                break;
            }
        }
        let attacked = progress::snapshot(&other);
        let base = &attacked.bases[SECTOR];
        assert!(base.invaded && !base.available(false));
        let target = base.win_wave;
        assert!([20, 25, 30].contains(&target));
        assert_eq!(first.bases[SECTOR].items, base.items);
        play(&store, &clients, SECTOR, None).unwrap();
        let returning = store.load();
        {
            let r = returning.wave_rules.read();
            assert!(r.waves_enabled && !r.attack_mode);
            assert_eq!(r.win_wave, target);
        }
        let resume = load_tiles(&save, Some((returning.width, returning.height))).unwrap();
        assert_eq!(resume.campaign.bases[SECTOR], *base);
        returning
            .game_state
            .wave
            .store(target as u32 - 1, Ordering::Relaxed);
        outcome::check(&returning, &NOOP, Some(0));
        assert!(progress::snapshot(&returning).bases[SECTOR].invaded);
        returning
            .game_state
            .wave
            .store(target as u32, Ordering::Relaxed);
        outcome::check(&returning, &NOOP, Some(0));
        let recovered = progress::snapshot(&returning);
        assert!(recovered.bases[SECTOR].available(false));
        assert!(!recovered.bases[SECTOR].invaded);
        assert_eq!(recovered.bases[SECTOR].captures, 2);
        fs::remove_dir_all(dir).unwrap();
    }
}

fn account(item: usize, amount: i32, under_attack: bool) -> Base {
    let mut base = Base {
        has_core: true,
        waves: under_attack,
        capacity: 500,
        ..Default::default()
    };
    base.items[item] = amount;
    base
}

#[test]
fn campaign_rules_payments_and_content_packets_match_both_builds() {
    use crate::{
        game::campaign::tree::NODES,
        network::{
            codec::Writes, units::serialize_live_rules_json, wire::calls::encode_researched_frame,
        },
    };
    let mut trace = Vec::new();
    trace
        .write_utf(include_str!("../../../../game/technologies.tsv"))
        .unwrap();
    let builtins = std::env::var_os("OXIDE_CAMPAIGN_JAR").map(|path| {
        use crate::engine::campaign_maps::CampaignArchive;
        CampaignArchive::open(Path::new(&path), SimulationVersion::Current)
            .or_else(|_| CampaignArchive::open(Path::new(&path), SimulationVersion::Previous))
            .unwrap()
    });
    let store = initial("target/sector-caps.json".into(), SimulationVersion::Current);
    let view = store.load();
    let sectors = include_str!("../../../../game/sectors.tsv");
    let mut scenarios = 0;
    for line in sectors.lines().skip(1) {
        let id = line.split_once('\t').unwrap().0;
        for attack in [false, true] {
            let raw = serde_json::json!({"attackMode":attack,"waves":!attack,
                "waveTeam":if id.starts_with("erekir-"){3}else{2},
                "planet":playable(id).unwrap().0,
                "allowEditRules":true,"infiniteResources":true,"canGameOver":true,
                "allowEditWorldProcessors":true,"worldProcessorPlayerLink":true,
                "teams":{"2":{"buildSpeedMultiplier":1.25},"3":{"buildSpeedMultiplier":0.75}}})
            .to_string();
            let (rules, warnings) = rules(MapRuleSource::parse(&raw), id);
            assert!(warnings.is_empty(), "{id} {warnings:?}");
            trace.write_utf(&raw).unwrap();
            trace
                .write_utf(&serialize_live_rules_json(&raw, &rules))
                .unwrap();
            scenarios += 1;
        }
        if let Some(jar) = &builtins {
            let entry = preset(id).unwrap();
            let bytes = jar.read(entry).unwrap();
            let meta = crate::engine::world_stream::msav_metadata(&bytes).unwrap();
            let (rules, warnings) = rules(MapRuleSource::parse(&meta.rules), id);
            assert!(warnings.is_empty(), "{id} {warnings:?}");
            let encoded = serialize_live_rules_json(&meta.rules, &rules);
            trace.write_utf(&entry.map_path()).unwrap();
            trace.write_i(crc32fast::hash(&bytes) as i32).unwrap();
            trace.write_i(encoded.len() as i32).unwrap();
            trace.extend_from_slice(encoded.as_bytes());
            *view.wave_rules.write() = rules;
            for block in 339..=344 {
                use crate::network::world::{register_team_core, TeamCore};
                register_team_core(
                    &view,
                    19,
                    TeamCore {
                        block,
                        position: (5 << 16) | 5,
                        health: 100.,
                        max_health: 100.,
                    },
                );
                trace
                    .write_i(crate::network::economy::team_unit_cap(&view, 19))
                    .unwrap();
            }
            scenarios += 1;
        }
    }
    assert_eq!(scenarios, if builtins.is_some() { 285 } else { 190 });

    for n in &*NODES {
        let frame = encode_researched_frame(n.kind, n.id).unwrap();
        trace.write_utf(n.name).unwrap();
        trace.extend_from_slice(&frame);
    }

    for (planet, live, item, projects) in [
        (
            "serpulo",
            "serpulo-170",
            0,
            ["conveyor", "junction", "junction", "router"],
        ),
        (
            "erekir",
            "erekir-10",
            16,
            ["duct", "duct-router", "duct-router", "duct-bridge"],
        ),
    ] {
        let mut c = Campaign::default();
        let ids = [
            live.to_string(),
            format!("{planet}-2"),
            format!("{planet}-3"),
            format!("{planet}-4"),
            if planet == "serpulo" {
                "erekir-5"
            } else {
                "serpulo-5"
            }
            .into(),
        ];
        for (id, (n, frozen)) in
            ids.iter()
                .zip([(7, true), (2, false), (8, false), (400, true), (400, false)])
        {
            c.bases.insert(id.clone(), account(item, n, frozen));
            trace.write_utf(id).unwrap();
            trace.write_i(n).unwrap();
            trace.write_bool(frozen).unwrap();
        }
        c.active = Some(live.to_string());
        c.discover(0, item as i16);
        c.automatic();
        trace.write_s(item as i16).unwrap();
        // The game's ObjectMap orders sector keys by JVM identity hash.
        // Emit both donor orders for the same quantities, and let the
        // inspector select one from the cache keys before checking amounts.
        let mut reverse_ids = ids.clone();
        reverse_ids.swap(1, 2);
        let mut reverse = c.clone();
        for (key, other) in reverse_ids.iter().zip(&ids) {
            reverse.bases.insert(key.clone(), c.bases[other].clone());
        }
        for (step, project) in projects.into_iter().enumerate() {
            if step == 2 {
                c = serde_json::from_slice(&serde_json::to_vec(&c).unwrap()).unwrap();
                c.bases.get_mut(live).unwrap().items[item] = 200;
                reverse.bases.get_mut(live).unwrap().items[item] = 200;
            }
            let payment = c.research(live, project).unwrap();
            let second = reverse.research(live, project).unwrap();
            assert_eq!(payment.spent, second.spent);
            assert_eq!(payment.finished, second.finished);
            trace.write_utf(project).unwrap();
            trace.write_bool(payment.finished).unwrap();
            trace.write_i(payment.spent[item]).unwrap();
            let paid = c
                .paid
                .get(&format!("{planet}/{project}"))
                .map(|p| p[item])
                .unwrap_or(0);
            trace.write_i(paid).unwrap();
            for (base, order) in [(&c, &ids), (&reverse, &reverse_ids)] {
                for id in order {
                    trace.write_i(base.bases[id].items[item]).unwrap();
                }
            }
        }
        let next = if item == 0 { "frozenForest" } else { "aegis" };
        trace.write_utf(next).unwrap();
        trace.write_bool(c.has(next)).unwrap();
        c.bases.get_mut(live).unwrap().capture();
        c.automatic();
        assert!(c.has(next));
        trace.write_bool(c.has(next)).unwrap();
    }
    if let Some(dir) = std::env::var_os("OXIDE_CORE_FIXTURES") {
        fs::create_dir_all(&dir).unwrap();
        fs::write(Path::new(&dir).join("campaign.bin"), trace).unwrap();
    }
}

#[test]
fn defeated_base_stays_lost_across_restart_and_named_slot_restore() {
    use crate::network::wire::persistence::{
        apply_loaded_wave_rules, checkpoint_rules_json, persist_tiles,
    };
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let dir = PathBuf::from(format!(
            "target/failed-base-{}-{}",
            std::process::id(),
            version.name()
        ));
        fs::create_dir_all(&dir).unwrap();
        let save = dir.join("world.json");
        let store = initial(save.clone(), version);
        let clients = DashMap::new();

        // A failed final rename must discard only the unpublished files.
        fs::create_dir(&save).unwrap();
        assert!(play(&store, &clients, "groundZero", None).is_err());
        let folder = dir.join("campaign-sectors");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        fs::remove_dir(&save).unwrap();
        play(&store, &clients, "groundZero", None).unwrap();
        let w = store.load();
        let active = load_tiles(&save, None).unwrap();
        let mut document: serde_json::Value =
            serde_json::from_slice(&fs::read(&save).unwrap()).unwrap();
        let bad = dir.join("bad.json");
        document["map_name"] = "serpulo-64".into();
        fs::write(&bad, serde_json::to_vec(&document).unwrap()).unwrap();
        assert!(load_tiles(&bad, None).is_err());
        document["map_name"] = "serpulo-170".into();
        let mut rules: serde_json::Value =
            serde_json::from_str(document["rules_json"].as_str().unwrap()).unwrap();
        rules["planet"] = "erekir".into();
        document["rules_json"] = rules.to_string().into();
        fs::write(&bad, serde_json::to_vec(&document).unwrap()).unwrap();
        assert!(load_tiles(&bad, None).is_err());

        // A forced end leaves a physical core. The host ledger owns the
        // decision to release the base, independently of that block.
        super::super::emit_game_over_packet(&w, &NOOP);
        assert!(team_core_snapshot(&w, 1)
            .iter()
            .any(|core| core.health > 0.));
        persist_tiles(
            &save,
            &w.tiles,
            &w.game_state,
            &w.enemies,
            &w.base_buildings,
            &w.player_profiles,
            &w.building_commands,
            &w.unit_orders,
            &w.team_build_plans.read(),
            w.as_ref(),
            &w.logic_flags,
            &w.puddles,
            checkpoint_rules_json(&w),
        )
        .unwrap();
        let lost = load_tiles(&save, None).unwrap();
        for _ in 0..2 {
            apply_loaded_wave_rules(&w, &active);
            assert!(!w.game_state.game_over.load(Ordering::Acquire));
            assert_eq!(*w.strategy.winner.lock(), None);
            assert!(progress::snapshot(&w).bases["serpulo-170"].has_core);
            apply_loaded_wave_rules(&w, &lost);
            assert!(w.game_state.game_over.load(Ordering::Acquire));
            assert_eq!(*w.strategy.winner.lock(), Some(2));
            let after = progress::snapshot(&w);
            let base = &after.bases["serpulo-170"];
            assert!(!base.has_core);
            assert_eq!(base.losses, 1);
            assert!(base.items.iter().all(|&n| n == 0));
        }
        play(&store, &clients, "groundZero", None).unwrap();
        let next = store.load();
        assert!(!next.game_state.game_over.load(Ordering::Acquire));
        let after = progress::snapshot(&next);
        assert!(after.bases["serpulo-170"].has_core);
        assert_eq!(after.bases["serpulo-170"].losses, 1);
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn lost_serpulo_sector_preserves_neutral_ruins_and_ghosts_but_erekir_resets() {
    use crate::network::{
        buildings::construction::{dynamic_at, effective_block, replacement, work},
        world::UnitBuildPlan,
    };
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        for (name, detour, clear) in [
            ("groundZero", false, false),
            ("groundZero", true, false),
            ("groundZero", true, true),
            ("onset", true, false),
        ] {
            let dir = PathBuf::from(format!(
                "target/ruins-{}-{}-{name}-{detour}-{clear}",
                std::process::id(),
                version.name()
            ));
            fs::create_dir_all(&dir).unwrap();
            let save = dir.join("world.json");
            let store = initial(save.clone(), version);
            let clients = DashMap::new();
            // Use the same checked-in terrain for each planet. The client
            // smoke uses Onset itself from the pinned official build.
            let terrain = (name == "onset").then_some("groundZero");
            play(&store, &clients, name, terrain).unwrap();
            let w = store.load();
            let id = resolve_sector(name).unwrap();
            if clear {
                progress::command(
                    &w,
                    &NOOP,
                    CampaignCommand::Rule {
                        key: "clearSectorOnLose".into(),
                        value: "true".into(),
                    },
                )
                .unwrap();
            }
            let owner = w.wave_rules.read().default_team;
            let spawn = team_core_snapshot(&w, owner)[0].position;
            let block = if name == "onset" { 235 } else { 216 };
            let mut sites = vec![];
            'outer: for y in (6..w.height - 6).step_by(7) {
                for x in (6..w.width - 6).step_by(7) {
                    let p = (x << 16) | y;
                    let plan = UnitBuildPlan {
                        position: p,
                        block,
                        rotation: 0,
                        breaking: false,
                        config: vec![0],
                    };
                    if effective_block(&w, p) == 0 && work::ruin_fits(&w, owner, &plan) {
                        replacement::set_block(&w, p, block, owner, 0).unwrap();
                        sites.push(p);
                        if sites.len() == 64 {
                            break 'outer;
                        }
                    }
                }
            }
            assert!(sites.len() >= 16);
            replacement::set_block(&w, spawn, 0, 0, 0).unwrap();
            assert!(team_core_snapshot(&w, owner).is_empty());
            outcome::check(&w, &NOOP, Some(0));
            assert!(!progress::snapshot(&w).bases[&id].has_core);
            assert!(w.game_state.game_over.load(Ordering::Acquire));
            if detour {
                host_map(&store, &clients, "maze", "survival", None).unwrap();
            }
            play(&store, &clients, name, terrain).unwrap();
            let fresh = store.load();
            let p = progress::snapshot(&fresh);
            assert_eq!(p.bases[&id].losses, 1);
            assert!(p.bases[&id].has_core);
            let plans = fresh.team_build_plans.read();
            let mut survivors = 0;
            let mut blueprints = 0;
            for pos in sites.iter().copied() {
                if let Some(t) = dynamic_at(&fresh, pos).filter(|t| t.block == block) {
                    assert_eq!(t.team, 0);
                    assert!(t.health > 0. && t.health <= crate::game::content::block_health(block));
                    survivors += 1;
                }
                blueprints += plans
                    .teams
                    .iter()
                    .filter(|entry| entry.team == i32::from(owner))
                    .flat_map(|entry| &entry.plans)
                    .filter(|b| {
                        b.block == block && i32::from(b.x) == pos >> 16 && b.y == pos as i16
                    })
                    .count();
            }
            if name == "onset" || clear {
                assert_eq!((survivors, blueprints), (0, 0));
            } else {
                assert!(survivors > 0);
                assert_eq!(blueprints, sites.len());
            }
            eprintln!(
                "{version:?} map={name} detour={detour} survivors={survivors} plans={blueprints}"
            );
            let loaded = load_tiles(&save, Some((fresh.width, fresh.height))).unwrap();
            assert_eq!(loaded.team_build_plans, *plans);
            drop(plans);
            fs::remove_dir_all(dir).unwrap();
        }
    }
}

mod recovery;
mod resume;
