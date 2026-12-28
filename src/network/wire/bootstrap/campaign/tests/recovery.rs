//! Match the saved world on both sides of Control.playSector's recovery.
//! Space out sites so the same set of targets includes survivors and victims.
use super::*;
use crate::{
    engine::{msav_roundtrip::export_msav_world, typeio::TeamBlockPlan},
    network::{
        buildings::{
            construction::{add_team_plan, effective_block, replacement, work},
            data::BuildingData,
            power::apply_configuration,
        },
        simulation::remaining::restore_pending_from_construct,
        world::UnitBuildPlan,
    },
};

fn available(w: &DynamicWorld, key: i32, block: i16) -> bool {
    let p = UnitBuildPlan {
        position: key,
        block,
        rotation: 0,
        breaking: false,
        config: vec![0],
    };
    effective_block(w, key) == 0 && work::ruin_fits(w, 1, &p)
}

fn defenses(w: &DynamicWorld) {
    let mut n = 0;
    for y in (6..w.height - 6).step_by(6) {
        for x in (6..w.width - 10).step_by(8) {
            let key = x << 16 | y;
            let kind = n % 10;
            let block = [216, 218, 257, 264, 5, 5, 302, 302, 216, 217][kind];
            let linked = (x + 3) << 16 | y;
            if !available(w, key, block) || (block == 302 && !available(w, linked, 306)) {
                continue;
            }
            n += 1;
            let owner = u8::from(!matches!(kind, 7 | 8));
            replacement::set_block(w, key, block, owner, 0).unwrap();
            if block == 302 {
                replacement::set_block(w, linked, 306, owner, 0).unwrap();
                assert!(apply_configuration(w, key, &[8, 1, 0, 3, 0, 0]));
            }
            if block == 5 {
                let mut t = w.tiles.get_mut(&key).unwrap();
                t.stored_amount = 264;
                t.stored_item = if kind == 5 { 264 } else { 0 };
                t.production_progress = 0.375;
                if kind == 5 {
                    t.building_data = Some(Box::new(BuildingData::Deconstruction));
                } else {
                    t.config = vec![5, 0, 0, 1];
                }
            } else if block == 264 {
                w.tiles.get_mut(&key).unwrap().config = vec![5, 0, 0, 1];
            }
        }
    }
    assert!(n >= 20);
    restore_pending_from_construct(w);
    for x in [4, 5, 6] {
        add_team_plan(
            w,
            1,
            TeamBlockPlan {
                x,
                y: 4,
                block: 264,
                rotation: 0,
                config: vec![5, 0, 0, 1],
            },
        );
    }
}

#[test]
fn defeat_preserves_the_order_of_ruins_power_links_and_interrupted_plans() {
    let archive = std::env::var_os("OXIDE_RECOVERY_CASES").map(PathBuf::from);
    let version = profile();
    let scratch = PathBuf::from(format!("target/recovery-{}", std::process::id()));
    fs::create_dir_all(&scratch).unwrap();
    for (i, terrain) in ["groundZero", "maze", "groundZero", "maze"]
        .into_iter()
        .enumerate()
    {
        let round = |stage: &str| {
            let path = scratch.join(format!("{i}-{stage}.json"));
            let state = initial(path, version);
            play(&state, &DashMap::new(), "groundZero", Some(terrain)).unwrap();
            state.load()
        };
        let dump = |stage: &str, w: &DynamicWorld| {
            if let Some(root) = &archive {
                fs::write(
                    root.join(format!("{i}-{stage}.msav")),
                    export_msav_world(w).unwrap(),
                )
                .unwrap();
            }
        };
        let lost = round("lost");
        let fresh = round("fresh");
        let core = team_core_snapshot(&lost, 1)[0].position;
        assert_eq!(team_core_snapshot(&fresh, 1)[0].position, core);
        defenses(&lost);
        replacement::set_block(&lost, core, 0, 0, 0).unwrap();
        if i >= 2 {
            for (index, overlay) in lost.overlays.iter().enumerate() {
                if *overlay == 1 {
                    let x = index as i32 % lost.width;
                    let y = index as i32 / lost.width;
                    lost.game_state
                        .extras
                        .overlay_overrides
                        .insert((x << 16) | y, 0);
                }
            }
        }
        dump("lost", &lost);
        dump("fresh", &fresh);
        progress::ruins::restore(&lost, &fresh, core);
        let survivors = fresh
            .tiles
            .iter()
            .filter(|t| t.team == 0 && t.block == 5)
            .count();
        assert_eq!(survivors > 0, i >= 2);
        restore_pending_from_construct(&fresh);
        assert!(fresh.pending_builds.iter().all(|t| t.team != 0));
        dump("result", &fresh);
        let restored: Vec<_> = fresh
            .tiles
            .iter()
            .filter(|t| t.team == 0 && matches!(t.block, 302 | 306))
            .map(|t| t.clone())
            .collect();
        let mut neutral_links = 0;
        for t in restored {
            assert!(!t.enabled);
            let old = lost.tiles.get(&t.position).unwrap();
            if old.team == 0 {
                assert_eq!(t.power_links, old.power_links);
                neutral_links += old.power_links.len();
            } else {
                assert!(t.power_links.is_empty());
            }
        }
        if i == 1 {
            assert!(neutral_links > 0);
        }
        let plans = fresh.team_build_plans.read();
        let queue = &plans.teams.iter().find(|t| t.team == 1).unwrap().plans;
        assert!(queue.len() > 3);
        assert_eq!(queue.last().unwrap().x, 4);
    }
    fs::remove_dir_all(scratch).unwrap();
}

fn profile() -> SimulationVersion {
    std::env::var_os("OXIDE_CAMPAIGN_JAR").map_or(SimulationVersion::Current, |path| {
        [SimulationVersion::Current, SimulationVersion::Previous]
            .into_iter()
            .find(|&v| {
                crate::engine::campaign_maps::CampaignArchive::open(Path::new(&path), v).is_ok()
            })
            .unwrap()
    })
}

#[test]
fn relaunch_uses_the_original_landing_site_only_when_preset_and_size_match() {
    let root = std::env::var_os("OXIDE_RECOVERY_CASES").map(PathBuf::from);
    let scratch = PathBuf::from(format!("target/relaunch-{}", std::process::id()));
    fs::create_dir_all(&scratch).unwrap();
    let clients = DashMap::new();
    let mut results = Vec::new();
    for i in 0..3 {
        let store = initial(scratch.join(format!("{i}.json")), profile());
        play(&store, &clients, "groundZero", None).unwrap();
        let lost = store.load();
        let original = team_core_snapshot(&lost, 1)[0].position;
        replacement::set_block(&lost, original, 0, 0, 0).unwrap();
        let changed = scratch.join("alternate.msav");
        let others = [112 << 16 | 40, 112 << 16 | 80];
        let restart = if i == 2 {
            "maze"
        } else {
            for key in others {
                assert_ne!(key, original);
                replacement::set_block(&lost, key, 339, 1, 0).unwrap();
            }
            assert_eq!(team_core_snapshot(&lost, 1).len(), 2);
            let bytes = export_msav_world(&lost).unwrap();
            fs::write(&changed, &bytes).unwrap();
            if let Some(root) = &root {
                fs::write(root.join("alternate.msav"), bytes).unwrap();
            }
            for key in others {
                replacement::set_block(&lost, key, 0, 0, 0).unwrap();
            }
            changed.to_str().unwrap()
        };
        add_team_plan(
            &lost,
            1,
            TeamBlockPlan {
                x: 4,
                y: 4,
                rotation: 0,
                block: 216,
                config: vec![0],
            },
        );
        outcome::check(&lost, &NOOP, Some(0));
        assert!(!progress::snapshot(&lost).bases["serpulo-170"].has_core);
        if i == 1 {
            host_map(&store, &clients, "maze", "survival", None).unwrap();
        }
        play(&store, &clients, "groundZero", Some(restart)).unwrap();
        let w = store.load();
        let cores = team_core_snapshot(&w, 1);
        let carried = w.team_build_plans.read().teams.iter().any(|t| {
            t.team == 1
                && t.plans
                    .iter()
                    .any(|p| p.x == 4 && p.y == 4 && p.block == 216)
        });
        assert_eq!(carried, i != 2);
        assert_eq!(cores.len(), 1);
        assert_eq!(cores[0].position == original, i != 2);
        let state = progress::snapshot(&w);
        assert_eq!(
            state.bases["serpulo-170"].origin.as_ref().unwrap().core,
            cores[0].position
        );
        assert!(w.game_state.extras.destruction.lock().lost_cores.is_empty());
        for v in [
            lost.width,
            lost.height,
            original,
            cores[0].position,
            i32::from(cores[0].block),
        ] {
            results.extend_from_slice(&v.to_be_bytes());
        }
        for amount in &items_for_team(&w, 1)[..crate::state::campaign::ITEMS] {
            results.extend_from_slice(&amount.to_be_bytes());
        }
    }
    if let Some(root) = root {
        fs::write(root.join("relaunch.bin"), results).unwrap();
    }
    fs::remove_dir_all(scratch).unwrap();
}
