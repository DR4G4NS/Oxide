//! StatusComp still updates an aircraft between its last live turn and
//! impact. A unit read from MSAV can incur its first death in this interval.
use super::*;
use crate::{
    game::{
        status::{sync_legacy_view, ActiveStatus},
        unit_types::unit_stats,
    },
    network::{outbound::capture::CapturedPackets, units::StatusContainer},
};

const SCENARIOS: [&[(i16, f32)]; 13] = [
    &[(1, 12.5)],
    &[(1, 16.)],
    &[(16, 30.), (1, 16.)],
    &[(9, 8.5), (8, 19.)],
    &[(13, 15.), (14, 7.5)],
    &[(13, 20.)],
    &[(21, 3.5), (2, 16.), (19, 40.)],
    &[(6, 0.25), (10, 13.), (20, 34.5)],
    &[(1, 8.)],
    &[(8, 25.), (16, 22.5), (1, 35.)],
    &[(13, 50.)],
    // A lethal pulse followed by a heal in the same unit update. Reversing
    // the entries changes both the health multiplier and the lethal edge.
    &[(1, 2.), (13, 50.)],
    &[(13, 50.), (1, 2.)],
];

fn play(name: &str, source: &[u8], id: i32, mode: usize, resume: bool) -> (Vec<u8>, usize, usize) {
    let mut w = load_msav_world(source, name).unwrap();
    w.game_state
        .start_hosting(name.into(), crate::state::game_state::GameMode::Survival);
    if matches!(mode, 0 | 4 | 7) {
        kill_enemy(&w, &NOOP, id);
    }
    let mut bytes = vec![];
    let mut hits = 0;
    let mut flights = 0;
    assert_eq!(w.enemies.contains_key(&id), mode >= 11);
    for tick in 1..=49 {
        if resume && matches!(tick, 6 | 23 | 41) {
            w = std::sync::Arc::new(restarted(&w, name, source));
        }
        let out = CapturedPackets::default();
        *w.game_state.simulation_time.write() = tick as f32;
        // Each tick starts a fresh barrier pass. Recovery rejoins the
        // ordinary group without applying velocity or regeneration twice.
        assert!(w.game_state.is_active(), "{name} tick {tick} paused");
        crate::network::combat::begin_unit_frame(&w, &out, 1.);
        crate::network::simulation::waves::live(&w, &out, 1.);
        let events = out.death_sequence(id);
        hits += usize::from(events == 1 || events == 12);
        bytes.write_b(events).unwrap();
        let units = w.synced_units();
        bytes.write_bool(!units.is_empty()).unwrap();
        if let [u] = units.as_slice() {
            assert_eq!(u.id, id);
            flights += 1;
            bytes
                .write_bool(!w.enemies.contains_key(&id) && w.descending_controller(id).is_none())
                .unwrap();
            let a = u.status_aggregate();
            for n in [
                u.health,
                u.shield,
                u.elevation,
                u.x,
                u.y,
                u.velocity_x,
                u.velocity_y,
                u.rotation,
                a.speed,
                a.health,
                a.damage,
                a.reload,
                a.build_speed,
                a.drag,
            ] {
                bytes.write_f(n).unwrap();
            }
            bytes.write_bool(a.disarmed).unwrap();
            for &(effect, _) in SCENARIOS[mode] {
                bytes
                    .write_f(
                        u.statuses
                            .iter()
                            .find(|s| s.effect == effect)
                            .map_or(0., |s| s.time),
                    )
                    .unwrap();
            }
        } else {
            assert!(units.is_empty());
        }
    }
    let survivors = w.synced_units();
    if matches!(mode, 10 | 12) {
        assert_eq!(survivors.len(), 1, "{name}");
        assert!(
            survivors[0].health > 0. && w.enemies.contains_key(&id),
            "{name}"
        );
    } else {
        assert!(survivors.is_empty(), "{name} survived");
    }
    (bytes, hits, flights)
}

#[test]
fn falling_statuses_expire_damage_heal_and_preserve_order_through_restart() {
    let dir = std::env::var_os("OXIDE_FALL_EFFECTS").map(PathBuf::from);
    let mut bytes = Vec::new();
    let (mut cases, mut hits, mut flights) = (0, 0, 0);
    for kind in [15, 21, 24, 35, 52, 58] {
        for (mode, effects) in SCENARIOS.iter().enumerate() {
            let (mut w, _) = test_world();
            w.floors.fill(33);
            {
                let mut rules = w.wave_rules.write();
                rules.waves_enabled = false;
                rules.unit_cap = 100;
                rules.unit_cap_variable = false;
                rules.unit_crash_damage_multiplier = 0.;
                rules.damage_explosions = false;
                rules.env = 1;
            }
            let id = spawn_unit_world(&w, kind, 1, 120., 160., 90.).unwrap();
            {
                let mut u = w.enemies.get_mut(&id).unwrap();
                u.elevation = 0.875;
                let stats = unit_stats(kind).unwrap();
                u.health = match mode {
                    0 | 4 | 7 => stats.health,
                    8 => -stats.health * stats.wreck_health_multiplier + 0.04,
                    10 => -0.025,
                    11 | 12 => 0.166,
                    _ => -11.5,
                };
                u.shield = match mode {
                    0 => 1.,
                    2 => 150.,
                    3 => 1.9,
                    9 => 0.5,
                    _ => 0.,
                };
                u.statuses = effects
                    .iter()
                    .map(|&(status, time)| ActiveStatus::simple(status, time))
                    .collect();
                let (effect, time) = sync_legacy_view(&u.statuses);
                u.status_effect = effect;
                u.status_duration = time;
            }
            let name = format!("effects-{kind}-{mode}");
            let source = save_msav_world(&w).unwrap();
            let (run, n, m) = play(&name, &source, id, mode, false);
            let (restored, k, l) = play(&name, &source, id, mode, true);
            assert_eq!((n, m), (k, l), "{name}");
            assert_eq!(run.len(), restored.len(), "{name}");
            if let Some(i) = run.iter().zip(&restored).position(|(a, b)| a != b) {
                panic!("{name} resume byte {i} {} vs {}", run[i], restored[i]);
            }
            bytes.write_s(kind).unwrap();
            bytes.write_b(mode as u8).unwrap();
            bytes.write_i(id).unwrap();
            bytes.write_b(effects.len() as u8).unwrap();
            for &(effect, _) in *effects {
                bytes.write_s(effect).unwrap();
            }
            bytes.extend(run);
            cases += 1;
            hits += n;
            flights += m;
            if let Some(path) = &dir {
                fs::write(path.join(format!("{name}.msav")), source).unwrap();
            }
        }
    }
    eprintln!("Flight effects cases={cases} flights={flights} deaths={hits}");
    assert_eq!((cases, flights, hits), (78, 3379, 34));
    if let Some(path) = dir {
        fs::write(path.join("effects.bin"), bytes).unwrap();
    }
}
