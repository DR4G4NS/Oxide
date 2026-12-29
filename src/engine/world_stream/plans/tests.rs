mod buildings;
mod orders;
use super::*;
use crate::{
    engine::{
        msav_roundtrip::{apply_msav_entities, export_msav_world},
        save_io::write_msav_content_region,
        typeio::TeamBlockPlan,
        world_stream::{self, embedded_map_template, embedded_template, entity_content::NAMES},
    },
    network::{
        buildings::construction::network_template_with_plans,
        codec::Writes,
        wire::{
            bootstrap::fresh_world_from_template,
            persistence::{
                checkpoint_rules_json, load_tiles, persist_world_sync, snapshot_persisted_world,
            },
        },
    },
    state::game_state::GameState,
};
use std::{fs, path::PathBuf};

fn reverse_names() -> Vec<u8> {
    let mut header = vec![10];
    for (kind, names) in NAMES.iter().enumerate().filter(|(_, v)| !v.is_empty()) {
        header.push(kind as u8);
        header.write_s(names.len() as i16 + 1).unwrap();
        header.write_utf("unavailable-in-this-build").unwrap();
        for name in names.iter().rev() {
            header.write_utf(name).unwrap();
        }
    }
    header
}

fn settings() -> Vec<Vec<u8>> {
    let mut array = vec![22];
    array.write_i(13).unwrap();
    for kind in [0, 1, 4, 5, 6, 7, 9, 13, 16, 17] {
        array.extend([5, kind, 0, 2]);
    }
    array.extend([23, 0, 3, 15, 4, 5, 4, 0, 0]);
    let mut text = vec![4];
    text.write_typeio_string(Some(&"工場\0🛠".repeat(170)))
        .unwrap();
    let mut lead = vec![5, 0];
    lead.write_s(NAMES[0].len() as i16 - 1).unwrap();
    let mut node = lead.clone();
    node[0] = 9;
    vec![
        vec![0],
        lead,
        node,
        vec![5, 4, 0, 1],
        array,
        vec![5, 6, 0, 3],
        vec![5, 0, 0, 0],
        vec![5, 4, 127, 1],
        vec![5, 1, 255, 255],
        vec![23, 0, 1],
        vec![15, 2],
        vec![10, 1],
        text,
        vec![4, 0],
    ]
}

fn modern(n: i16, sorter: i16) -> Vec<u8> {
    let configs = settings();
    let mut plans = TeamBlocks::default();
    for (team, count) in [(1, n), (2, 13), (5, 9), (261, 3)] {
        let mut group = TeamPlans {
            team,
            plans: vec![],
        };
        for i in 0..count {
            let index = if i == count - 1 {
                12
            } else {
                i as usize % configs.len()
            };
            let plan = TeamBlockPlan {
                x: i % 100 + 1,
                y: i / 100 + 1,
                rotation: i % 8,
                block: sorter,
                config: configs[index].clone(),
            };
            group.plans.push(plan.clone());
            if i % 3 == 1 {
                group.plans.push(TeamBlockPlan {
                    rotation: -4,
                    block: 0,
                    config: vec![1, 0, 0, 0, 19],
                    ..plan
                });
            }
        }
        plans.teams.push(group);
    }
    plans.encode().unwrap()
}

fn obsolete_groups() -> Vec<u8> {
    let mut bytes = vec![3];
    for lengths in [&[0_u16, 31][..], &[], &[1, 32768, u16::MAX]] {
        bytes.write_i(lengths.len() as i32).unwrap();
        for &n in lengths {
            bytes.extend(n.to_be_bytes());
            bytes.extend((0..n).map(|i| i as u8));
        }
    }
    bytes
}

fn legacy() -> Vec<u8> {
    let mut raw = vec![];
    raw.write_i(2).unwrap();
    for n in [1501, 2] {
        raw.write_i(1).unwrap();
        raw.write_i(n).unwrap();
        for i in 0..n {
            for value in [(i % 70) as i16, 3, 5, 1] {
                raw.write_s(value).unwrap();
            }
            raw.write_i(100 - i).unwrap();
        }
    }
    raw.extend(obsolete_groups());
    raw
}

fn player_world(world: &crate::network::world::DynamicWorld) -> Vec<u8> {
    let template = network_template_with_plans(world).unwrap();
    world_stream::personalize_for_session(
        &template,
        world_stream::StreamPlayer {
            id: 1_000_001,
            name: "Builder",
            color: 0,
            position: Some((40., 60.)),
            team: 1,
            admin: false,
        },
        (1, 70., 500.),
        (90, 23),
        Some(world),
    )
    .unwrap()
}

#[test]
fn restored_team_plans_keep_large_queues_and_resolve_the_source_registry() {
    let header = write_msav_content_region().unwrap();
    let reversed = reverse_names();
    let sorter = crate::game::block_names::block_id_from_name("sorter").unwrap();
    let old_sorter = NAMES[1].len() as i16 - sorter;
    let mut trace = Vec::new();
    trace.write_i(6).unwrap();
    let mut live = TeamBlocks::default();
    for (version, mapping, raw) in [
        (11, &header, modern(1000, sorter)),
        (11, &reversed, modern(1001, old_sorter)),
        (11, &reversed, modern(4097, old_sorter)),
        (1, &header, obsolete_groups()),
        (2, &header, obsolete_groups()),
        (3, &reversed, legacy()),
    ] {
        trace.push(version);
        trace.extend(mapping);
        trace.extend(&raw);
        let ids = EntityContent::read(mapping).unwrap();
        let decoded = if version <= 3 {
            let v = i32::from(version);
            let complete = world_stream::extract_legacy_entities(&raw, v).unwrap();
            assert!(world_stream::extract_legacy_entities(&raw[..raw.len() - 1], v).is_err());
            let mut extra = raw;
            extra.push(0);
            assert!(world_stream::extract_legacy_entities(&extra, v).is_err());
            complete
        } else {
            raw
        };
        let (untouched, bytes) = TeamBlocks::decode(&decoded).unwrap();
        assert_eq!(decoded.len(), bytes);
        assert_eq!(untouched.encode().unwrap(), decoded);
        let mut result = restore(&decoded, &ids, version == 3).unwrap();
        trace.extend(result.encode().unwrap());
        let team = &result.teams[0].plans;
        if version < 3 {
            assert!(team.is_empty());
            assert_eq!(result.teams.len(), 1);
        } else if version == 3 {
            assert_eq!(team.len(), 1503);
            assert_eq!(team[0], team[1501]);
        } else {
            assert_eq!(result.teams.len(), 3);
            assert_eq!(result.teams[2].plans.len(), 3);
            assert!(team.iter().all(|p| p.block == sorter));
            assert_eq!(team[1].rotation, 1);
            if team.len() == 4097 {
                assert_eq!(team[1].config, [5, 0, 0, 1]);
                assert_eq!(team[2].config, [9, 0, 0, 1]);
                assert_eq!(team[4].config[5..9], [5, 0, 0, 20]);
                assert_eq!(team[7].config, [5, 4, 0, 0]);
                result.teams.truncate(1);
                live = result;
            }
        }
    }
    assert_eq!(live.teams[0].plans.len(), 4097);
    let start = |template| {
        fresh_world_from_template(&GameState::new(), template, "plans".into(), PathBuf::new())
            .unwrap()
    };
    // First project the 158.1 template under the live header. Splicing
    // current IDs directly into the historical header changes their names.
    let fresh = start(embedded_map_template().unwrap());
    let canonical = network_template_with_plans(&fresh).unwrap();
    let template = world_stream::replace_team_blocks(&canonical, &live).unwrap();
    let world = start(template);
    assert_eq!(*world.team_build_plans.read(), live);
    let checkpoint = snapshot_persisted_world(
        &world.tiles,
        &world.game_state,
        &world.enemies,
        &world.base_buildings,
        &world.player_profiles,
        &world.building_commands,
        &world.unit_orders,
        &world.team_build_plans.read(),
        &world,
        &world.logic_flags,
        &world.puddles,
        checkpoint_rules_json(&world),
    );
    let path = PathBuf::from("target").join(format!("plans-{}.json", std::process::id()));
    persist_world_sync(&path, &checkpoint).unwrap();
    let loaded = load_tiles(&path, Some((world.width, world.height))).unwrap();
    fs::remove_file(&path).unwrap();
    assert_eq!(loaded.team_build_plans, live);
    *world.team_build_plans.write() = loaded.team_build_plans;
    let save = export_msav_world(&world).unwrap();
    let next = start(world_stream::replace_map_from_msav(embedded_template(), &save).unwrap());
    apply_msav_entities(&next, &save).unwrap();
    assert_eq!(*next.team_build_plans.read(), live);
    let join = player_world(&next);
    assert_eq!(world_stream::inspect_team_plans(&join).unwrap(), live);
    if let Some(dir) = std::env::var_os("OXIDE_SAVED_PLANS") {
        let dir = PathBuf::from(dir);
        fs::write(dir.join("plans-header.bin"), header).unwrap();
        fs::write(dir.join("saved-plans.bin"), trace).unwrap();
        fs::write(dir.join("plans.msav"), save).unwrap();
        fs::write(dir.join("plans.net"), join).unwrap();
        fs::write(dir.join("world-plans.bin"), live.encode().unwrap()).unwrap();
    }
}

#[test]
fn team_queue_allocation_is_bounded_even_for_truncated_tables() {
    for n in [-1, 1001, i32::MAX] {
        let mut raw = vec![];
        for i in [1, 1, n] {
            raw.write_i(i).unwrap();
        }
        assert!(TeamBlocks::decode(&raw).is_err());
        assert!(world_stream::extract_legacy_entities(&raw, 3).is_err());
    }
}
