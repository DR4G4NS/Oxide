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
    let version =
        std::env::var_os("OXIDE_CAMPAIGN_JAR").map_or(SimulationVersion::Current, |path| {
            [SimulationVersion::Current, SimulationVersion::Previous]
                .into_iter()
                .find(|&v| {
                    crate::engine::campaign_maps::CampaignArchive::open(Path::new(&path), v).is_ok()
                })
                .unwrap()
        });
    let scratch = PathBuf::from(format!("target/recovery-{}", std::process::id()));
    fs::create_dir_all(&scratch).unwrap();
    for (i, terrain) in ["groundZero", "maze"].into_iter().enumerate() {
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
        dump("lost", &lost);
        dump("fresh", &fresh);
        progress::ruins::restore(&lost, &fresh, core);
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
