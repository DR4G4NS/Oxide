//! Outcomes observed on a paused headless server, with no wave timer or
//! controller movement between the input and the state check.
use super::*;
use crate::network::{
    protocol::{
        CLEAR_OBJECTIVES_PACKET_ID, SECTOR_CAPTURE_PACKET_ID, SET_RULES_PACKET_ID,
        UPDATE_GAME_OVER_PACKET_ID,
    },
    simulation::outcome,
    world::unregister_team_core,
};
use std::{
    cell::RefCell,
    sync::{atomic::Ordering, Arc},
};

#[derive(Default)]
struct Packets(RefCell<Vec<Vec<u8>>>);
impl FrameEmit for Packets {
    fn broadcast(&self, frame: Vec<u8>) {
        if matches!(
            frame[2],
            CLEAR_OBJECTIVES_PACKET_ID
                | SECTOR_CAPTURE_PACKET_ID
                | SET_RULES_PACKET_ID
                | UPDATE_GAME_OVER_PACKET_ID
        ) {
            self.0.borrow_mut().push(frame);
        }
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

fn record(world: &DynamicWorld, trace: &mut Vec<u8>, hostile: bool) -> (usize, usize, usize) {
    let packets = Packets::default();
    outcome::check(world, &packets, Some(u32::from(hostile)));
    trace
        .write_bool(world.game_state.game_over.load(Ordering::Acquire))
        .unwrap();
    let winner = *world.strategy.winner.lock();
    trace.write_s(winner.map_or(-1, i16::from)).unwrap();
    let r = world.wave_rules.read();
    for flag in [
        r.waves_enabled,
        r.attack_mode,
        r.disable_world_processors,
        r.is_ai_team(r.wave_team),
        r.is_ai_team(r.default_team),
    ] {
        trace.write_bool(flag).unwrap();
    }
    let cap_teams = [r.default_team, r.wave_team, 6, 255];
    drop(r);
    for team in cap_teams {
        trace
            .write_i(crate::network::economy::team_unit_cap(world, team))
            .unwrap();
    }
    let r = world.wave_rules.read();
    let packets = packets.0.into_inner();
    trace.write_b(packets.len() as u8).unwrap();
    let mut captures = 0;
    let mut phase = 0;
    for frame in packets {
        if frame[2] == SECTOR_CAPTURE_PACKET_ID {
            captures += 1;
            assert!(!r.waves_enabled && !r.attack_mode && r.disable_world_processors);
            assert!(r.objectives.is_empty());
            assert!(world
                .strategy
                .markers
                .read()
                .as_ref()
                .is_some_and(|m| m.0.is_empty()));
        }
        if frame[2] == SET_RULES_PACKET_ID {
            phase += 1;
            assert!(!r.waves_enabled && r.attack_mode && !r.disable_world_processors);
        }
        trace.extend(frame);
    }
    (usize::from(winner.is_some()), captures, phase)
}

#[test]
fn server_outcomes_use_live_rules_and_distinguish_sector_capture_from_game_over() {
    let mut trace = Vec::new();
    trace
        .write_utf(include_str!("../../../game/sectors.tsv"))
        .unwrap();
    let mut totals = (0, 0, 0, 0);
    for mode in 0..20 {
        for roster in 0..8 {
            for (player, enemy) in [(1, 2), (7, 5)] {
                let mut world = authority_world();
                world.strategy.map_has_cores = true;
                world.network_template =
                    Arc::new(crate::engine::world_stream::embedded_template().to_vec());
                world.game_state.is_paused.store(true, Ordering::Relaxed);
                let waves = !matches!(mode, 1..=4 | 13 | 16);
                let attack = matches!(mode, 2..=4 | 7 | 12 | 13 | 16);
                let pvp = matches!(mode, 3 | 4 | 6 | 16);
                let editor = matches!(mode, 4 | 8 | 17);
                let can_end = !matches!(mode, 9 | 18);
                let sandbox = matches!(mode, 5 | 7);
                let win = if matches!(mode, 0 | 5 | 6 | 11 | 12 | 14 | 15 | 17 | 18 | 19) {
                    9
                } else {
                    0
                };
                let wave = if mode == 11 { 8 } else { 9 };
                let sector = match mode {
                    10..=13 | 17..=19 => "serpulo-170",
                    14 | 15 => "erekir-36",
                    16 => "erekir-10",
                    _ => "",
                };
                let spawn = mode != 19;
                let hostile = matches!(mode, 1 | 6 | 13 | 15);
                if spawn {
                    world.enemy_spawns.write().push((2, 2));
                }
                world.game_state.wave.store(wave, Ordering::Relaxed);
                let label = format!("mode={mode} roster={roster} player={player} enemy={enemy}");
                trace.write_utf(&label).unwrap();
                trace.write_b(player).unwrap();
                trace.write_b(enemy).unwrap();
                {
                    let mut r = world.wave_rules.write();
                    r.default_team = player;
                    r.wave_team = enemy;
                    r.waves_enabled = waves;
                    r.attack_mode = attack;
                    r.pvp = pvp;
                    r.editor = editor;
                    r.can_game_over = can_end;
                    r.infinite_resources = sandbox;
                    r.disable_unit_cap = mode == 15;
                    r.unit_cap = 17;
                    r.unit_cap_variable = false;
                    r.win_wave = win;
                    r.details.sector = (!sector.is_empty()).then(|| sector.to_string());
                }
                for flag in [waves, attack, pvp, editor, can_end, sandbox, mode == 15] {
                    trace.write_bool(flag).unwrap();
                }
                trace.write_i(win).unwrap();
                trace.write_i(wave as i32).unwrap();
                trace.write_utf(sector).unwrap();
                trace.write_bool(spawn).unwrap();
                trace.write_bool(hostile).unwrap();
                let mut cores = vec![(0, (5 << 16) | 5)];
                if roster & 4 != 0 {
                    cores.push((4, (19 << 16) | 31));
                }
                if roster & 2 != 0 {
                    cores.push((enemy, EAST));
                }
                if roster & 1 != 0 {
                    cores.push((player, WEST));
                }
                trace.write_b(cores.len() as u8).unwrap();
                for (team, pos) in cores {
                    trace.write_b(team).unwrap();
                    trace.write_i(pos).unwrap();
                    place(&world, pos, 339, team);
                }
                let (over, captured, changed) = record(&world, &mut trace, hostile);
                totals.0 += 1;
                totals.1 += over;
                totals.2 += captured;
                totals.3 += changed;
                let repeat = mode == 14 && roster & 1 != 0;
                trace.write_bool(repeat).unwrap();
                if repeat {
                    unregister_team_core(&world, enemy, EAST);
                    let (_, captures, _) = record(&world, &mut trace, hostile);
                    totals.0 += 1;
                    totals.2 += captures;
                    assert_eq!(captures, 1, "{label}");
                }
            }
        }
    }
    eprintln!(
        "steps={} winners={} captures={} changes={}",
        totals.0, totals.1, totals.2, totals.3
    );
    assert_eq!(totals, (328, 140, 48, 16));
    if let Some(path) = std::env::var_os("OXIDE_CORE_FIXTURES") {
        std::fs::write(std::path::Path::new(&path).join("rounds.bin"), trace).unwrap();
    }
}

#[test]
fn campaign_rts_changes_only_reset_non_player_wave_controllers() {
    use crate::network::units::authority_tests::unit;
    use crate::{
        network::{simulation::campaign, world::UnitAuthority},
        state::{campaign::Base, CampaignCommand},
    };
    let mut w = authority_world();
    w.network_template = Arc::new(crate::engine::world_stream::embedded_template().to_vec());
    let id = "serpulo-170".to_string();
    {
        let mut r = w.wave_rules.write();
        r.attack_mode = true;
        r.details.sector = Some(id.clone());
        r.wave_team = 2;
        r.default_team = 1;
        let mut c = w.game_state.extras.campaign.lock();
        c.active = Some(id.clone());
        c.bases.insert(
            id,
            Base {
                has_core: true,
                archive: Some(10),
                ..Default::default()
            },
        );
    }
    let controller = UnitAuthority::Player { player_id: 43 };
    let auto = UnitAuthority::DefaultAi;
    for (i, team, authority) in [
        (1, 2, auto),
        (2, 2, controller),
        (3, 1, UnitAuthority::Command),
    ] {
        w.enemies.insert(i, unit(i, team, authority));
    }
    let packets = Packets::default();
    let edit = |key: &str, value: &str| {
        campaign::command(
            &w,
            &packets,
            CampaignCommand::Rule {
                key: key.into(),
                value: value.into(),
            },
        )
    };
    let before = w.wave_rules.read().clone();
    for (name, value) in [
        ("rtsAI", "yes"),
        ("difficulty", "unknown"),
        ("unsupported", "1"),
    ] {
        assert!(edit(name, value).is_err());
        assert_eq!(*w.wave_rules.read(), before);
    }
    assert!(packets.0.borrow().is_empty());
    for (choice, expected) in [("true", UnitAuthority::Command), ("false", auto)] {
        edit("rtsAI", choice).unwrap();
        assert_eq!(w.enemies.get(&1).unwrap().authority, expected);
        assert_eq!(w.enemies.get(&2).unwrap().authority, controller);
        assert_eq!(w.enemies.get(&3).unwrap().authority, UnitAuthority::Command);
    }
    assert_eq!(packets.0.borrow().len(), 2);
}

#[test]
fn wave_dispatch_distinguishes_an_already_due_wave_from_a_suspended_timer() {
    use crate::network::{outbound::NOOP, simulation::simulate_waves_and_enemies};
    let mut data = Vec::new();
    let mut fired = 0;
    let mut ticks = 0;
    for mode in 0..128_u8 {
        let w = authority_world();
        let state = &w.game_state;
        state.is_paused.store(mode & 1 != 0, Ordering::Relaxed);
        state.game_over.store(mode & 2 != 0, Ordering::Relaxed);
        {
            let mut rules = w.wave_rules.write();
            rules.editor = true;
            rules.waves_enabled = mode & 4 != 0;
            rules.wave_timer = mode & 8 != 0;
            rules.wait_enemies = mode & 16 != 0;
            rules.win_wave = if mode & 32 != 0 { 8 } else { 9 };
            rules.wave_spacing = 178.25;
        }
        if mode & 64 != 0 {
            w.enemies.insert(
                81,
                super::super::authority_tests::unit(81, 2, UnitAuthority::DefaultAi),
            );
        }
        for remaining in [-1., 0., 0.5, 1., 90.] {
            ticks += 1;
            state.wave.store(8, Ordering::Relaxed);
            *state.wave_time.write() = remaining;
            simulate_waves_and_enemies(&w, &NOOP, 1.);
            let wave = state.wave.load(Ordering::Relaxed);
            fired += wave - 8;
            data.write_b(mode).unwrap();
            data.write_f(remaining).unwrap();
            data.write_i(wave as i32).unwrap();
            data.write_f(*state.wave_time.read()).unwrap();
            if remaining <= 0. && mode & 5 == 4 {
                assert_eq!(wave, 9);
            }
        }
    }
    assert_eq!((ticks, fired), (640, 74));
    if let Some(dir) = std::env::var_os("OXIDE_CORE_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("clock.bin"), data).unwrap();
    }
}
