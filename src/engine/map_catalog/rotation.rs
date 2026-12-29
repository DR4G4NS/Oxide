use super::*;
use crate::{
    compat_target::SimulationVersion, network::codec::Writes, state::administration::Administration,
};
use std::{fs, path::PathBuf};

#[test]
fn fresh_servers_shuffle_but_legacy_rotations_and_pending_overrides_survive() {
    let path = PathBuf::from(format!("target/map-selection-{}.json", std::process::id()));
    let fresh = Administration::unloaded(path.clone(), 0, String::new());
    assert_eq!(fresh.shuffle_mode(), "custom");
    // A configured selection, including the previous default, survives a restart.
    fresh.set_shuffle_mode("all");
    let restarted = Administration::unloaded(path.clone(), 0, String::new());
    restarted.try_load().unwrap();
    assert_eq!(restarted.shuffle_mode(), "all");
    fresh.queue_map("frontier".into());
    fresh.set_shuffle_mode("builtin");
    fresh.set_map_list(vec!["maze".into()]);
    fresh.set_map_index(3);
    let random = fresh.random_host("maze", None).unwrap();
    assert_ne!(random, "maze");
    assert_eq!(fresh.map_index(), 3);
    assert_eq!(fresh.advance_map().as_deref(), Some("frontier"));
    assert_eq!(fresh.advance_map().as_deref(), Some("maze"));
    fresh.set_shuffle_mode("none");
    assert!(fresh.random_host("maze", None).is_none());
    let auto = |a: &Administration| a.automatic_round(GameMode::Survival, "maze", None);
    fresh.queue_map("frontier".into());
    assert_eq!(auto(&fresh).as_deref(), Some("frontier"));
    assert!(auto(&fresh).is_none());
    restarted.try_load().unwrap();
    assert!(auto(&restarted).is_none());
    assert_eq!(restarted.advance_map().as_deref(), Some("maze"));
    let mut old: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    old.as_object_mut().unwrap().remove("stop_after_round");
    fs::write(&path, old.to_string()).unwrap();
    restarted.try_load().unwrap();
    assert_eq!(auto(&restarted).as_deref(), Some("maze"));
    old.as_object_mut().unwrap().remove("shuffle_mode");
    fs::write(&path, old.to_string()).unwrap();
    let legacy = Administration::unloaded(path.clone(), 0, String::new());
    legacy.try_load().unwrap();
    assert_eq!(legacy.shuffle_mode(), "none");
    assert_eq!(legacy.advance_map().as_deref(), Some("maze"));
    fs::remove_file(path).unwrap();
}

#[test]
fn the_rotation_checks_every_possible_first_map_and_consumes_overrides_once() {
    use MapFilter::*;
    let output = std::env::var_os("OXIDE_ROTATION").map(PathBuf::from);
    let root = output
        .clone()
        .unwrap_or_else(|| PathBuf::from(format!("target/map-rotation-{}", std::process::id())));
    let custom = root.join("maps");
    fs::create_dir_all(custom.join("local")).unwrap();
    let jar = output.as_ref().map(|_| {
        let path = PathBuf::from(std::env::var_os("OXIDE_CAMPAIGN_JAR").unwrap());
        CampaignArchive::open(&path, SimulationVersion::Current)
            .or_else(|_| CampaignArchive::open(&path, SimulationVersion::Previous))
            .unwrap()
    });
    let mut trace = Vec::new();
    for n in 0..=2 {
        if n > 0 {
            let (input, file) = if n == 1 {
                ("groundZero", "local/first.MSAV")
            } else {
                ("frozenForest", "winter.msav")
            };
            fs::copy(
                format!("third_party/mindustry-maps/{input}.msav"),
                custom.join(file),
            )
            .unwrap();
        }
        let catalog = MapCatalog::from_paths(jar.as_ref(), &custom);
        assert_eq!(catalog.names(Custom).len(), n);
        if n == 1 {
            let found = catalog.lookup("[scarlet]GROUND_zero[]").unwrap();
            assert_eq!(Path::new(&found), Path::new("local/first"));
            assert_eq!(
                catalog
                    .clone()
                    .shuffled(Custom, &[], GameMode::Pvp, &found)
                    .as_ref(),
                Some(&found)
            );
        }
        if n == 2 {
            assert_eq!(catalog.lookup("Frozen Forest").as_deref(), Some("winter"));
        }
        if jar.is_none() {
            continue;
        }
        let mut names = catalog.names(All);
        assert_eq!(names.len(), 18 + n);
        assert!(catalog.lookup("Canyon").is_none());
        if n == 2 {
            for key in &names {
                let title = &catalog.0[key].title;
                let upper = title.replace(' ', "_").to_uppercase();
                for query in [title.to_owned(), upper.clone(), format!("[red]{upper}[]")] {
                    assert_eq!(catalog.lookup(&query).as_ref(), Some(key));
                    trace.write_utf(&query).unwrap();
                }
                trace.write_utf(key).unwrap();
                trace
                    .write_i(crc32fast::hash(&catalog.load(key).unwrap().unwrap()) as i32)
                    .unwrap();
            }
        }
        names.push(String::new());
        for previous in &names {
            for mode in ["survival", "pvp", "sandbox", "attack", "editor"] {
                for (shuffle, pool) in [
                    ("all", Some(All)),
                    ("custom", Some(Custom)),
                    ("builtin", Some(Default)),
                    ("none", None),
                ] {
                    let allowed = pool
                        .map(|pool| {
                            catalog
                                .clone()
                                .eligible(pool, &[], GameMode::from_name(mode).unwrap(), previous)
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    for value in [previous.as_str(), mode, shuffle, &allowed.join(",")] {
                        trace.write_utf(value).unwrap();
                    }
                }
            }
        }
    }
    if let Some(output) = output {
        fs::write(output.join("rotation.bin"), trace).unwrap();
    } else {
        fs::remove_dir_all(root).unwrap();
    }
}
