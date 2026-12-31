//! The map's objective counts reset at sector boundaries. Two visits to
//! Serpulo share one history across a visit to Erekir and JSON recovery.
use super::*;
use crate::{
    network::{
        buildings::construction::{finish_pending_break, finish_pending_build},
        combat::{enemy::destroy_building, kill_enemy},
        economy::create_unit_for_block,
        outbound::NOOP,
        simulation::campaign,
        wire::persistence::{checkpoint_rules_json, load_tiles, persist_tiles},
        world::{BuildActivity, DynamicTile, PendingBreak, PendingBuild},
    },
    state::campaign::{Campaign, PlanetStats},
};
use std::time::Instant;

fn counts(out: &mut Vec<u8>, table: impl IntoIterator<Item = (i16, u32)>) {
    let rows = table.into_iter().collect::<Vec<_>>();
    out.write_s(rows.len() as i16).unwrap();
    for (id, n) in rows {
        out.write_s(id).unwrap();
        out.write_i(n as i32).unwrap();
    }
}

fn snapshot(w: &DynamicWorld, out: &mut Vec<u8>) {
    let m = w.game_state.game_stats.read();
    for n in [
        m.buildings_built,
        m.buildings_deconstructed,
        m.buildings_destroyed,
        m.units_created,
        m.enemy_units_destroyed,
        m.waves_lasted,
    ] {
        out.write_i(n as i32).unwrap();
    }
    counts(out, m.placed_block_count.iter().copied());
    counts(out, m.destroyed_block_count.iter().copied());
    drop(m);
    let progress = w.game_state.extras.campaign.lock();
    let empty = PlanetStats::default();
    for planet in ["serpulo", "erekir"] {
        let p = progress.statistics.get(planet).unwrap_or(&empty);
        for n in [p.sectors_captured, p.sectors_lost, p.waves_lasted] {
            out.write_i(n as i32).unwrap();
        }
        for map in [
            &p.buildings_built,
            &p.buildings_deconstructed,
            &p.buildings_destroyed,
            &p.enemy_buildings_destroyed,
            &p.units_produced,
            &p.units_destroyed,
            &p.enemy_units_destroyed,
        ] {
            counts(out, map.iter().map(|(&id, &n)| (id, n)));
        }
    }
}

fn checkpoint(w: &DynamicWorld) {
    let path = std::path::PathBuf::from(format!(
        "target/counters-{}-{}.json",
        std::process::id(),
        rand::random::<u64>()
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
        checkpoint_rules_json(w),
    )
    .unwrap();
    let loaded = load_tiles(&path, Some((w.width, w.height))).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(
        loaded.campaign.statistics,
        w.game_state.extras.campaign.lock().statistics
    );
    *w.game_state.extras.campaign.lock() = loaded.campaign;
    *w.game_state.game_stats.write() = loaded.game_stats;
}

fn run(w: &DynamicWorld, action: u8, team: u8, id: i16, actor: i16) {
    let position = (35 << 16) | 40;
    let mut builder = test_session(7);
    builder.unit_id = -1;
    if actor >= 0 {
        builder.unit_id = 190001;
        w.enemies.insert(
            builder.unit_id,
            super::super::authority_tests::unit(builder.unit_id, actor as u8, Default::default()),
        );
    }
    match action {
        0 => {
            let pending = PendingBuild {
                activity: BuildActivity::Place,
                position,
                block: id,
                previous_block: 0,
                rotation: 0,
                config: vec![0],
                occupied: vec![position],
                team,
                builder: builder.clone(),
                last_seen: Instant::now(),
                assist_progress: 0.,
                remaining_ticks: 0.,
                applied_assist: 0.,
            };
            w.pending_builds.insert(position, pending.clone());
            finish_pending_build(w, &NOOP, pending.clone()).unwrap();
            finish_pending_build(w, &NOOP, pending).unwrap();
            assert_eq!(w.tiles.get(&position).unwrap().block, id);
        }
        1 => {
            let pending = PendingBreak {
                position,
                block: id,
                occupied: vec![position],
                dynamic: true,
                team,
                builder: builder.clone(),
                last_seen: Instant::now(),
                remaining_ticks: 0.,
            };
            w.pending_breaks.insert(position, pending.clone());
            finish_pending_break(w, &NOOP, pending.clone()).unwrap();
            finish_pending_break(w, &NOOP, pending).unwrap();
            assert!(w.tiles.get(&position).is_none_or(|t| t.block == 0));
        }
        2 => {
            place(w, position, id, team);
            if id == 5 {
                w.tiles.get_mut(&position).unwrap().stored_amount = 216;
            }
            destroy_building(w, &NOOP, position);
            assert_eq!(w.tiles.get(&position).unwrap().block, 0);
        }
        3 => {
            let factory = DynamicTile {
                position,
                team,
                block: 416,
                ..Default::default()
            };
            assert!(create_unit_for_block(w, &factory, id).is_some());
        }
        4 => {
            let unit = spawn_unit_world(w, id, team, 80., 64., 0.).unwrap();
            kill_enemy(w, &NOOP, unit);
            assert!(!w.enemies.contains_key(&unit));
        }
        5 => spawn_wave(w, &NOOP),
        6 => campaign::captured(w, &NOOP),
        7 => campaign::lost(w),
        8 => {
            spawn_unit_world(w, id, team, 80., 64., 0.).unwrap();
        }
        _ => unreachable!(),
    }
    w.enemies.remove(&builder.unit_id);
}

#[test]
fn map_objectives_and_campaign_statistics_follow_event_teams_across_sector_visits() {
    let mut progress = Campaign::default();
    let mut data = Vec::new();
    for sector in [
        None,
        Some("serpulo-170"),
        Some("erekir-10"),
        Some("serpulo-64"),
    ] {
        let w = scenario(6, 1);
        *w.game_state.extras.campaign.lock() = progress;
        if let Some(id) = sector {
            campaign::test_base(&w, id);
            *w.game_state.map_name.write() = id.to_owned();
            w.wave_rules.write().planet = crate::game::campaign::playable(id).unwrap().0.to_owned();
        }
        {
            let mut r = w.wave_rules.write();
            r.infinite_resources = true;
            r.damage_explosions = false;
            r.ghost_blocks = false;
        }
        w.game_state
            .infinite_resources
            .store(true, Ordering::Relaxed);
        let mut rows = Vec::new();
        for default in [1u8, 2, 4] {
            for team in [1u8, 2, 4] {
                for (action, id, actor) in [
                    (0u8, 216, -1),
                    (1, 216, i16::from(team)),
                    (0, 218, i16::from(default)),
                    (1, 218, -1),
                    (2, 216, -1),
                    (2, 5, -1),
                    (3, 0, -1),
                    (3, 1, -1),
                    (4, 0, -1),
                    (4, 1, -1),
                    (8, 0, -1),
                ] {
                    rows.push((default, action, team, id, actor));
                }
            }
            rows.push((default, 2, 0, 216, -1));
            rows.push((default, 5, 2, 0, -1));
        }
        if sector.is_some() {
            rows.extend([(1, 6, 1, 0, -1), (1, 7, 1, 0, -1)]);
        }
        data.write_s(rows.len() as i16).unwrap();
        for (index, (default, action, team, id, actor)) in rows.into_iter().enumerate() {
            if index == 49 || index == 103 {
                checkpoint(&w);
            }
            w.wave_rules.write().default_team = default;
            run(&w, action, team, id, actor);
            data.extend_from_slice(&[default, action, team]);
            data.write_s(id).unwrap();
            data.write_s(actor).unwrap();
            snapshot(&w, &mut data);
        }
        let stats = w.game_state.game_stats.read();
        assert_eq!(
            (stats.buildings_built, stats.buildings_deconstructed),
            (12, 6)
        );
        assert_eq!(
            (
                stats.buildings_destroyed,
                stats.enemy_units_destroyed,
                stats.units_created
            ),
            (6, 12, 6)
        );
        assert_eq!(stats.waves_lasted, 0);
        assert_eq!(stats.placed_block_count.iter().map(|s| s.1).sum::<u32>(), 6);
        drop(stats);
        progress = w.game_state.extras.campaign.lock().clone();
        progress.validate().unwrap();
    }
    assert_eq!(progress.statistics.len(), 2);
    assert_eq!(progress.statistics["serpulo"].sectors_captured, 2);
    assert_eq!(progress.statistics["erekir"].waves_lasted, 3);
    if let Some(path) = std::env::var_os("OXIDE_GAME_STATS_FIXTURES") {
        std::fs::write(std::path::Path::new(&path).join("game-counters.bin"), data).unwrap();
    }
}

#[test]
fn ai_finishing_a_site_counts_once_per_map_and_planet_even_outside_visibility() {
    use crate::network::{
        buildings::construction::{construct_block_id, work::Site},
        simulation::units::finish_ai_reconstruction,
    };
    for (sector, planet, block) in [
        ("serpulo-170", "serpulo", 216),
        ("erekir-10", "erekir", 235),
    ] {
        let w = scenario(6, 1);
        campaign::test_base(&w, sector);
        *w.game_state.map_name.write() = sector.to_owned();
        let mut expected = w.game_state.extras.destruction.lock().rand.clone();
        {
            let mut rules = w.wave_rules.write();
            rules.default_team = 1;
            rules.planet = planet.to_owned();
            rules.fog = true;
        }
        for (x, team) in [(35, 1), (43, 2)] {
            let position = (x << 16) | 40;
            place(&w, position, construct_block_id(block), team);
            w.tiles.get_mut(&position).unwrap().stored_amount = i32::from(block);
            let site = || Site {
                position,
                block,
                rotation: 0,
                team,
                config: vec![0],
                occupied: vec![position],
            };
            let first = finish_ai_reconstruction(&w, &NOOP, 191001, site());
            assert!(first);
            assert!(!finish_ai_reconstruction(&w, &NOOP, 191001, site()));
            if team == 1 {
                assert_eq!(
                    w.game_state
                        .extras
                        .destruction
                        .lock()
                        .rand
                        .clone()
                        .next_long(),
                    expected.next_long()
                );
            }
            checkpoint(&w);
            let stats = w.game_state.game_stats.read();
            assert_eq!(stats.buildings_built, 1);
            assert_eq!(stats.placed_block_count, [(block, 1)]);
            drop(stats);
            let campaign = w.game_state.extras.campaign.lock();
            assert_eq!(campaign.statistics[planet].buildings_built[&block], 1);
        }
    }
}
