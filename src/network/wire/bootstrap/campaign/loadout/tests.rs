use super::super::{launch_sector, play, tests::initial};
use super::*;
use crate::{
    compat_target::SimulationVersion,
    network::{
        buildings::construction::dynamic_at,
        codec::Writes,
        economy::{items_for_team, items_for_team_mut},
        outbound::NOOP,
        simulation::{campaign, outcome},
        world::team_core_snapshot,
    },
    state::campaign::Base,
};
use dashmap::DashMap;
use std::{
    fs,
    io::Write,
    path::PathBuf,
    sync::{atomic::Ordering, Arc},
};

fn blueprint(width: i16, config: i16) -> Vec<u8> {
    use flate2::{write::ZlibEncoder, Compression};
    let mut data = vec![];
    data.write_s(width).unwrap();
    data.write_s(5).unwrap();
    data.write_b(1).unwrap();
    data.write_utf("contentMap").unwrap();
    data.write_utf("{0:{lead:55}}").unwrap();
    data.write_b(3).unwrap();
    for name in ["core-shard", "sorter", "conveyor"] {
        data.write_utf(name).unwrap();
    }
    data.write_i(3).unwrap();
    for (index, x, rotation) in [(0, 1, 0), (1, 3, 0), (2, 4, 6)] {
        data.write_b(index).unwrap();
        data.write_s(x).unwrap();
        data.write_s(2).unwrap();
        if index == 1 {
            data.extend_from_slice(&[5, 0]);
            data.write_s(config).unwrap();
        } else {
            data.push(0);
        }
        data.write_b(rotation).unwrap();
    }
    let mut encoder = ZlibEncoder::new(b"msch\x01".to_vec(), Compression::fast());
    encoder.write_all(&data).unwrap();
    encoder.finish().unwrap()
}

#[test]
fn launch_debits_vanilla_cargo_core_and_schematic_and_maps_content_ids() {
    let dir = PathBuf::from(format!("target/launch-jvm-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("start.msch");
    let raw = blueprint(5, 55);
    fs::write(&path, &raw).unwrap();
    let mut data = vec![];
    for block in 0..447 {
        data.write_i(priority(block)).unwrap();
        for planet in ["serpulo", "erekir"] {
            data.push(supports(planet, block) as u8);
        }
    }
    for mask in 0..16 {
        let mut progress = Campaign::default();
        for (bit, id) in ["serpulo-246", "serpulo-244", "serpulo-242", "serpulo-27"]
            .into_iter()
            .enumerate()
        {
            if mask & (1 << bit) != 0 {
                progress.bases.insert(
                    id.into(),
                    Base {
                        has_core: true,
                        ..Default::default()
                    },
                );
            }
        }
        let enter = progress.can_enter("serpulo-27").is_ok();
        assert_eq!(enter, mask >= 7);
        data.push(enter as u8);
    }
    for sample in 0..5 {
        let (from, to, name, maximum) = match sample {
            0 => ("serpulo-170", "serpulo-64", "shard", 341),
            1 => ("serpulo-170", "serpulo-64", "foundation", 341),
            2 => ("serpulo-170", "serpulo-64", "nucleus", 341),
            3 => ("erekir-10", "erekir-88", "bastion", 342),
            _ => ("serpulo-170", "serpulo-64", "custom", 341),
        };
        let mut progress = Campaign {
            active: Some(from.into()),
            ..Default::default()
        };
        progress.bases.insert(
            from.into(),
            Base {
                has_core: true,
                core_size: block_size(maximum),
                capacity: 20000,
                items: [20000; ITEMS],
                ..Default::default()
            },
        );
        progress
            .unlocked
            .extend(["lead", "sorter", "conveyor", "frozenForest"].map(str::to_owned));
        let mut selection = LaunchSelection::default();
        if name == "custom" {
            selection.schematic = Some(path.to_str().unwrap().into());
        } else {
            selection.core = Some(name.into());
        }
        if sample != 3 {
            selection.items = vec![("copper".into(), 137), ("lead".into(), 45)];
        }
        let target = initial(dir.join("next.json"), SimulationVersion::Current).load();
        target.wave_rules.write().loadout = vec![(0, 100), (16, 555), (9, 135)];
        let plan = Deployment::plan(&target, &progress, to, &selection).unwrap();
        let center = (12 << 16) | 12;
        data.write_utf(from).unwrap();
        data.write_utf(to).unwrap();
        if sample == 4 {
            data.write_i(raw.len() as i32).unwrap();
            data.extend_from_slice(&raw);
        } else {
            data.write_i(0).unwrap();
        }
        let expense = plan.cost;
        let expected = plan.tiles.clone();
        let offset = plan.center;
        let cargo = plan.deploy(&mut progress, to, &target, 1, center).unwrap();
        assert_eq!(progress.bases[to].destination.as_deref(), Some(from));
        for (i, amount) in cargo.iter().enumerate() {
            data.write_i(expense[i]).unwrap();
            data.write_i(*amount).unwrap();
            data.write_i(progress.bases[from].items[i]).unwrap();
        }
        data.write_i(expected.len() as i32).unwrap();
        for tile in expected {
            let x = 12 + tile.x - offset.0;
            let y = 12 + tile.y - offset.1;
            let key = (i32::from(x) << 16) | i32::from(y);
            let live = dynamic_at(&target, key).unwrap();
            data.write_i(key).unwrap();
            data.write_s(live.block).unwrap();
            data.write_b(live.rotation).unwrap();
            let config = crate::network::buildings::config::selected_item(&live.config)
                .flatten()
                .unwrap_or(-1);
            if live.block == 264 {
                assert_eq!(config, 1);
            }
            data.write_s(config).unwrap();
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_CORE_FIXTURES") {
        fs::write(Path::new(&dir).join("loadout.bin"), data).unwrap();
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn launch_rejects_bad_designs_and_spends_once_even_with_failed_map_commit() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let dir = PathBuf::from(format!(
            "target/launch-cycle-{}-{}",
            std::process::id(),
            version.name()
        ));
        fs::create_dir_all(&dir).unwrap();
        let save = dir.join("world.json");
        let store = initial(save.clone(), version);
        let clients = DashMap::new();
        play(&store, &clients, "groundZero", None).unwrap();
        let w = store.load();
        let file = dir.join("start.msch");
        let mut selection = LaunchSelection {
            core: None,
            schematic: Some(file.to_str().unwrap().to_owned()),
            items: vec![("copper".into(), 126), ("lead".into(), 45)],
        };
        fs::write(&file, blueprint(5, 55)).unwrap();
        let attempt =
            |s: &LaunchSelection| launch_sector(&store, &clients, "frozenForest", s.clone());
        assert!(attempt(&selection).is_err());
        w.game_state.wave.store(10, Ordering::Relaxed);
        outcome::check(&w, &NOOP, Some(0));
        assert!(attempt(&selection).is_err());
        w.game_state
            .extras
            .campaign
            .lock()
            .unlocked
            .extend(["lead", "sorter", "conveyor", "frozenForest"].map(str::to_owned));
        let before = items_for_team(&w, 1);
        assert!(attempt(&selection).is_err());
        assert_eq!(items_for_team(&w, 1), before);
        *items_for_team_mut(&w, 1) = vec![4000; 22];
        for invalid in [blueprint(14, 55), blueprint(5, 56), vec![0, 1, 2]] {
            fs::write(&file, invalid).unwrap();
            assert!(attempt(&selection).is_err());
        }
        fs::write(&file, blueprint(5, 55)).unwrap();
        for item in [
            ("copper", 2),
            ("water", 1),
            ("beryllium", 1),
            ("graphite", 2001),
        ] {
            selection.items.push((item.0.to_owned(), item.1));
            assert!(attempt(&selection).is_err());
            selection.items.pop();
        }
        let archive = dir.join("campaign-sectors");
        let count = fs::read_dir(&archive).unwrap().count();
        let backup = dir.join("original.json");
        fs::rename(&save, &backup).unwrap();
        fs::create_dir(&save).unwrap();
        assert!(attempt(&selection).is_err());
        assert!(Arc::ptr_eq(&store.load(), &w));
        assert_eq!(fs::read_dir(&archive).unwrap().count(), count);
        assert_eq!(items_for_team(&w, 1), vec![4000; 22]);
        fs::remove_dir(&save).unwrap();
        fs::rename(&backup, &save).unwrap();
        attempt(&selection).unwrap();
        let next = store.load();
        let core = team_core_snapshot(&next, 1)[0];
        assert_eq!(&items_for_team(&next, 1)[..2], &[126, 45]);
        let sorter = dynamic_at(&next, core.position + (2 << 16)).unwrap();
        assert_eq!(sorter.block, 264);
        assert_eq!(sorter.config, vec![5, 0, 0, 1]);
        let p = campaign::snapshot(&next);
        assert_eq!(p.bases["serpulo-64"].attempts, 1);
        let balance = p.bases["serpulo-170"].items;
        assert_eq!(&balance[..2], &[2871, 3153]);
        assert!(attempt(&selection).is_err());
        play(&store, &clients, "groundZero", None).unwrap();
        assert_eq!(items_for_team(&store.load(), 1), balance);
        play(&store, &clients, "frozenForest", None).unwrap();
        assert_eq!(&items_for_team(&store.load(), 1)[..2], &[126, 45]);
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn attacked_live_sector_can_launch_from_an_archived_neighbor_without_spending_live_items() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let dir = PathBuf::from(format!(
            "target/launch-origin-{}-{}",
            std::process::id(),
            version.name()
        ));
        fs::create_dir_all(&dir).unwrap();
        let save = dir.join("world.json");
        let store = initial(save.clone(), version);
        let peers = DashMap::new();
        play(&store, &peers, "groundZero", None).unwrap();
        let initial = store.load();
        initial.game_state.wave.store(10, Ordering::Relaxed);
        outcome::check(&initial, &NOOP, Some(0));
        initial
            .game_state
            .extras
            .campaign
            .lock()
            .unlocked
            .insert("frozenForest".into());
        *items_for_team_mut(&initial, 1) = vec![4000; ITEMS];
        play(&store, &peers, "serpulo-1", Some("maze")).unwrap();
        let wave = store.load();
        wave.wave_rules.write().waves_enabled = true;
        *items_for_team_mut(&wave, 1) = vec![55; ITEMS];
        let options = LaunchSelection {
            items: vec![("copper".into(), 21)],
            ..Default::default()
        };
        launch_sector(&store, &peers, "frozenForest", options).unwrap();
        let live = store.load();
        let c = campaign::snapshot(&live);
        assert_eq!(
            c.bases["serpulo-64"].launched_from.as_deref(),
            Some("serpulo-170")
        );
        assert_eq!(c.bases["serpulo-1"].items, [55; ITEMS]);
        assert_eq!(&c.bases["serpulo-170"].items[..2], &[2979, 3200]);
        assert_eq!(items_for_team(&live, 1)[0], 21);
        play(&store, &peers, "groundZero", None).unwrap();
        assert_eq!(
            items_for_team(&store.load(), 1),
            c.bases["serpulo-170"].items
        );
        fs::remove_dir_all(dir).unwrap();
    }
}

fn linked_loadout() -> Vec<u8> {
    use crate::logic::LogicContainer;
    use flate2::{write::ZlibEncoder, Compression};
    let code = LogicContainer {
        source: "op add count count 1\nwrite count cell1 5".into(),
        names: vec!["cell1".into()],
        links: vec![(2, 0)],
    }
    .compress()
    .unwrap();
    let mut logic = vec![14];
    logic.write_i(code.len() as i32).unwrap();
    logic.extend(code);
    let mut data = vec![];
    for _ in 0..2 {
        data.write_s(13).unwrap();
    }
    data.push(1);
    data.write_utf("contentMap").unwrap();
    data.write_utf("{1:{copper-wall:500},6:{dagger:700}}")
        .unwrap();
    data.push(6);
    for name in [
        "core-shard",
        "micro-processor",
        "memory-cell",
        "payload-router",
        "bridge-conveyor",
        "power-node",
    ] {
        data.write_utf(name).unwrap();
    }
    let tiles = [
        (0, 6, 6, vec![0]),
        (1, 3, 3, logic),
        (2, 5, 3, vec![0]),
        (3, 2, 8, vec![5, 1, 1, 244]),
        (3, 10, 8, vec![5, 6, 2, 188]),
        (4, 1, 1, vec![7, 0, 0, 0, 3, 0, 0, 0, 0]),
        (4, 4, 1, vec![0]),
        (5, 1, 5, vec![8, 1, 0, 3, 0, 0]),
        (5, 4, 5, vec![8, 1, 255, 253, 0, 0]),
    ];
    data.write_i(tiles.len() as i32).unwrap();
    for (index, x, y, config) in tiles {
        data.push(index);
        data.write_s(x).unwrap();
        data.write_s(y).unwrap();
        data.extend(config);
        data.push(0);
    }
    let mut encoder = ZlibEncoder::new(b"msch\x01".to_vec(), Compression::fast());
    encoder.write_all(&data).unwrap();
    encoder.finish().unwrap()
}

#[test]
fn launched_controllers_and_payload_filters_resolve_against_the_new_core() {
    use crate::network::{
        buildings::config::selection, economy::spec::configured_link, simulation::simulate_logic,
    };
    let dir = PathBuf::from(format!("target/linked-launch-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("linked.msch");
    let raw = linked_loadout();
    fs::write(&path, &raw).unwrap();
    let mut trace = vec![];
    trace.write_i(raw.len() as i32).unwrap();
    trace.extend(raw);
    for (cx, cy) in [(12, 12), (26, 23)] {
        let w = initial(dir.join("active.json"), SimulationVersion::Current).load();
        let mut progress = Campaign {
            active: Some("serpulo-170".into()),
            ..Default::default()
        };
        progress.bases.insert(
            "serpulo-170".into(),
            Base {
                has_core: true,
                core_size: 5,
                capacity: 20000,
                items: [20000; ITEMS],
                ..Default::default()
            },
        );
        progress.unlocked.extend(
            [
                "frozenForest",
                "micro-processor",
                "memory-cell",
                "core-shard",
                "payload-router",
                "bridge-conveyor",
                "power-node",
                "copper-wall",
                "dagger",
            ]
            .map(str::to_owned),
        );
        let request = LaunchSelection {
            schematic: Some(path.to_str().unwrap().into()),
            ..Default::default()
        };
        let key = |x: i32, y: i32| ((x + cx - 6) << 16) | (y + cy - 6);
        let plan = Deployment::plan(&w, &progress, "serpulo-64", &request).unwrap();
        plan.deploy(&mut progress, "serpulo-64", &w, 1, key(6, 6))
            .unwrap();
        trace.write_i(cx).unwrap();
        trace.write_i(cy).unwrap();
        for x in [2, 10] {
            let filter = selection(&dynamic_at(&w, key(x, 8)).unwrap().config).unwrap();
            trace.write_b(filter.0).unwrap();
            trace.write_s(filter.1).unwrap();
        }
        let bridge = dynamic_at(&w, key(1, 1)).unwrap();
        let target = configured_link(&bridge, w.width, w.height).unwrap();
        assert_eq!(target, key(4, 1));
        trace.write_i(target).unwrap();
        for (a, b) in [(1, 4), (4, 1)] {
            let live = dynamic_at(&w, key(a, 5)).unwrap();
            assert_eq!(live.power_links, [key(b, 5)]);
            trace.write_i(live.power_links[0]).unwrap();
        }
        let cell = key(5, 3);
        for tick in 1..=480 {
            simulate_logic(&w, &NOOP, 1.);
            let live = dynamic_at(&w, cell).unwrap();
            let value = live.memory.get(5).copied().unwrap_or_default();
            trace.write_d(value).unwrap();
            if tick == 360 {
                let entry = crate::network::wire::encode_block_snapshot_entry(
                    &live,
                    &Default::default(),
                    Some(&w),
                )
                .unwrap();
                trace.write_i(entry.len() as i32).unwrap();
                trace.extend(entry);
            }
            if tick == 480 {
                assert!(value > 10.);
            }
        }
    }
    if let Some(out) = std::env::var_os("OXIDE_CORE_FIXTURES") {
        fs::write(Path::new(&out).join("linked-launch.bin"), trace).unwrap();
    }
    fs::remove_dir_all(dir).unwrap();
}
