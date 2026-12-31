//! Build a new sector through the normal SaveVersion path, including
//! derelict multi-block footprints. Apply live configuration handlers once
//! all buildings are registered, before the first immutable archive.
use super::{invalid, DynamicWorld, Result};
use crate::{
    engine::{
        arc_rand::ArcRand,
        base_parts::BaseParts,
        save_io::{write_msav_complete, MsavWorld},
        serpulo::region,
    },
    game::content::{block_health, block_stats},
    network::{
        units::rules::procedural::sector_spawns, wire::tile_config::apply_authorized_config,
        world::DynamicTile,
    },
};
use dashmap::DashMap;
use serde_json::json;

pub(super) type Configs = Vec<(i32, Vec<u8>)>;

pub(super) fn finish(w: &DynamicWorld, configs: Configs) {
    for (key, config) in configs {
        let Some(t) = w.tiles.get(&key).map(|t| t.clone()) else {
            continue;
        };
        // Some links are lost when decay destroys either endpoint.
        if t.config != config {
            apply_authorized_config(w, &t, &config);
        }
    }
}

pub(super) fn fresh(id: &str, parts: &BaseParts) -> Result<(Vec<u8>, Configs)> {
    let number = id
        .strip_prefix("serpulo-")
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| invalid("numbered sector generation is only available on Serpulo"))?;
    let area = region(number).ok_or_else(|| invalid("no generated sector at this address"))?;
    if parts.is_empty() {
        return Err(invalid(
            "numbered sectors require the matching local --campaign-jar for derelict designs",
        ));
    }
    let map = area.generate(parts, &mut ArcRand::new(rand::random()));
    let size = map.area.size as usize;
    let cells = DashMap::new();
    let mut configs = vec![];
    for ruin in map.ruins {
        let plan = ruin.plan;
        let key = i32::from(plan.x) << 16 | i32::from(plan.y);
        let b = block_stats(plan.block);
        let inventory = ruin
            .stock
            .map(|item| (item, b.item_capacity))
            .into_iter()
            .collect();
        cells.insert(
            key,
            DynamicTile {
                position: key,
                block: plan.block,
                rotation: plan.placed_rotation(),
                team: 0,
                enabled: false,
                config: vec![0],
                health: ruin.health,
                shield: b.shield_health,
                inventory,
                ..Default::default()
            },
        );
        if !plan.config.is_empty() && plan.config != [0] {
            configs.push((key, plan.config));
        }
    }
    cells.insert(
        map.spawn,
        DynamicTile {
            position: map.spawn,
            block: 339,
            team: 1,
            health: block_health(339),
            config: vec![0],
            ..Default::default()
        },
    );
    let level = area.threat;
    let rules = json!({
        "waves":true,"winWave":10+5*((level*10.) as i32).max(1),
        "waveSpacing":7800.-4200.*(level-0.4).max(0.),
        "enemyCoreBuildRadius":600.,"sector":id,"planet":"serpulo",
        "spawns":sector_spawns(number,level,false,false,map.naval),
        "weather":map.weather.iter().map(|w|w.json()).collect::<Vec<_>>(),
    });
    let meta = [
        ("name", id.into()),
        ("mapname", id.into()),
        ("width", size.to_string()),
        ("height", size.to_string()),
        ("rules", rules.to_string()),
        ("build", "160".into()),
        ("genfilters", "[]".into()),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_owned(), value))
    .collect();
    let bytes = write_msav_complete(
        &meta,
        crate::compat_target::CURRENT_SAVE_VERSION,
        &MsavWorld {
            width: size,
            height: size,
            floors: &map.floors,
            overlays: &map.overlays,
            blocks: &map.blocks,
            dynamic_tiles: &cells,
            team_blocks: None,
            enemy_units: &[],
            puddles: &[],
            runtime: None,
        },
    )?;
    Ok((bytes, configs))
}

#[cfg(test)]
#[test]
fn numbered_campaign_world_uses_the_normal_archive_and_join_paths() {
    use crate::{
        compat_target::SimulationVersion,
        engine::{campaign_maps::CampaignArchive, world_stream},
        network::{buildings::construction::project_world, world::WorldStore},
        state::game_state::GameState,
    };
    use std::{fs, path::PathBuf};
    let empty = BaseParts::default();
    assert!(fresh("erekir-0", &empty).is_err());
    assert!(fresh("serpulo-170", &empty).is_err());
    assert!(fresh("serpulo-1", &empty).is_err());
    let Some(dir) = std::env::var_os("OXIDE_NUMBERED_SECTORS") else {
        return;
    };
    let root = PathBuf::from(dir);
    let jar = PathBuf::from(std::env::var_os("OXIDE_CAMPAIGN_JAR").unwrap());
    let (version, archive) = [SimulationVersion::Current, SimulationVersion::Previous]
        .into_iter()
        .find_map(|v| CampaignArchive::open(&jar, v).ok().map(|a| (v, a)))
        .unwrap();
    let all = std::env::var_os("OXIDE_EXHAUSTIVE_SECTORS").is_some();
    let mut count = 0;
    for id in 0..272 {
        if region(id).is_none() || (!all && !matches!(id, 12 | 32 | 68 | 93)) {
            continue;
        }
        let state = GameState {
            simulation_version: version,
            campaign_archive: Some(archive.clone()),
            ..GameState::new()
        };
        let save = root.join("sector.json");
        let store = WorldStore::new(
            super::super::fresh_world_from_template(
                &state,
                world_stream::embedded_map_template().unwrap(),
                "maze".into(),
                save.clone(),
            )
            .unwrap(),
        );
        let name = format!("serpulo-{id}");
        let peers = DashMap::new();
        if id == 12 {
            use crate::network::{
                buildings::construction::replacement, economy::items_for_team_mut,
                world::team_core_snapshot,
            };
            let launch = || super::launch_sector(&store, &peers, &name, Default::default());
            assert!(launch().is_err());
            super::play(&store, &peers, "serpulo-152", Some("maze")).unwrap();
            let base = store.load();
            let core = team_core_snapshot(&base, 1)[0].position;
            replacement::set_block(&base, core, 340, 1, 0).unwrap();
            base.wave_rules.write().waves_enabled = false;
            *items_for_team_mut(&base, 1) = vec![4000; crate::state::campaign::ITEMS];
            launch().unwrap();
            let progress = super::progress::snapshot(&store.load());
            assert_eq!(
                progress.bases[&name].launched_from.as_deref(),
                Some("serpulo-152")
            );
            assert_eq!(&progress.bases["serpulo-152"].items[..2], &[3000, 3200]);
            assert!(launch().is_err());
            let retry = super::progress::snapshot(&store.load());
            assert_eq!(
                retry.bases["serpulo-152"].items,
                progress.bases["serpulo-152"].items
            );
        } else {
            super::play(&store, &peers, &name, None).unwrap_or_else(|err| panic!("{name} {err}"));
        }
        let w = store.load();
        let r = w.wave_rules.read();
        assert_eq!(r.details.sector.as_ref(), Some(&name));
        assert!(r.waves_enabled && !r.attack_mode);
        assert!(r.win_wave >= 15 && !r.spawn_groups.is_empty());
        drop(r);
        // Match only the input to PlayEvent. Check that the independent
        // reader also consumes exactly the same number of random draws.
        let start = w
            .game_state
            .extras
            .destruction
            .lock()
            .weather_start
            .unwrap();
        let end = w.game_state.extras.weather.read().random;
        let words = [start.0, start.1, end.0, end.1];
        fs::write(
            root.join(format!("{id}.weather")),
            words
                .into_iter()
                .flat_map(u64::to_be_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let projection = project_world(&w).unwrap();
        let join = world_stream::personalize_current_with_state_mode(
            &projection.template,
            1_000_001,
            "Explorer",
            -1,
            (80., 80.),
            1,
            *w.game_state.wave_time.read(),
            0.,
        )
        .unwrap();
        fs::write(root.join(format!("{id}.net")), join).unwrap();
        let (active, path) = super::restart(&save).unwrap().unwrap();
        assert_eq!(active, name);
        fs::copy(path, root.join(format!("{id}.save"))).unwrap();
        eprintln!("Generated {name} using build {}", version.name());
        count += 1;
    }
    assert_eq!(count, if all { 194 } else { 4 });
}
