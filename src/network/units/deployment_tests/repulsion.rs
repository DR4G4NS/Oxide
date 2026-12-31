//! The spawner's damage on wave arrival and the continuous radial force
//! in UnitComp are different effects. Observe motion without sending a wave.
use super::*;
use crate::network::{
    outbound::NOOP,
    simulation::frame,
    world::{ControlledUnit, UnitAuthority},
};

/// Remote units restore their last network pose between impulses. Their
/// accumulated velocity still goes through drag on each update.
fn pilot(w: &DynamicWorld, kind: i16, team: u8, x: f32, y: f32) -> (i32, i32) {
    let mut p = test_session(71);
    let slot = p.unit_id;
    let mut profile = respawn::fresh_profile(w, team, p.id, slot, p.uuid.clone());
    profile.core_kind = Some(if kind == 58 { 58 } else { 35 });
    profile.dead = false;
    profile.health = unit_stats(kind).unwrap().health;
    (profile.x, profile.y) = (x, y);
    (p.x, p.y) = (x, y);
    let id = if matches!(kind, 35 | 58) {
        w.register_unit_group(slot);
        slot
    } else {
        let id = spawn_unit_world(w, kind, team, x, y, 0.).unwrap();
        p.controlled_unit = ControlledUnit::Standard(id);
        w.enemies.get_mut(&id).unwrap().authority = UnitAuthority::Player { player_id: p.id };
        id
    };
    interpolation::reset(w, &p, std::time::Instant::now());
    w.players.insert(slot, profile);
    w.player_sessions.insert(slot, p);
    (id, slot)
}

#[test]
fn spawn_repulsion_accounts_for_radius_multiple_markers_and_wave_eligibility() {
    let mut data = Vec::new();
    let mut moving = [0; 2];
    for mode in 0..10u8 {
        for (kind, remote) in [0, 11, 15, 22, 24, 35, 38, 52, 54]
            .into_iter()
            .map(|k| (k, false))
            .chain([0, 35, 54, 58].into_iter().map(|k| (k, true)))
        {
            for (x, y) in [
                (128., 128.),
                (135., 140.),
                (147., 131.),
                (165., 128.),
                (179., 157.),
                (235., 158.),
            ] {
                let mut w = authority_world();
                w.core_position = -1;
                w.floors.fill(33);
                *w.enemy_spawns.write() = if mode == 3 {
                    vec![(16, 16), (22, 19)]
                } else {
                    vec![(16, 16)]
                };
                let team = if mode == 4 { 2 } else { 1 };
                let radius = if mode == 9 { 15. } else { 32. };
                let dt = if mode == 9 { 0.5 } else { 1. };
                {
                    let mut r = w.wave_rules.write();
                    r.pvp = true;
                    r.waves_enabled = mode != 0;
                    r.wave_team = if mode == 8 { 1 } else { 2 };
                    r.attack_mode = matches!(mode, 5 | 7);
                    r.spawn_groups.clear();
                    r.empty_spawn_override = matches!(mode, 1 | 5..=7);
                    r.drop_zone_radius = radius;
                    r.unit_cap = 100;
                    r.wave_timer = false;
                }
                if matches!(mode, 5 | 6) {
                    place(&w, (35 << 16) | 35, 339, 2);
                }
                *w.game_state.wave_time.write() = 1200.;
                *w.game_state.simulation_time.write() = 240.;
                w.game_state.extras.destruction.lock().rand.set_seed(725);
                let (id, slot) = if remote {
                    pilot(&w, kind, team, x, y)
                } else {
                    (spawn_unit_world(&w, kind, team, x, y, 0.).unwrap(), 0)
                };
                data.write_bool(remote).unwrap();
                data.write_b(mode).unwrap();
                data.write_s(kind).unwrap();
                data.write_i(id).unwrap();
                data.write_f(x).unwrap();
                data.write_f(y).unwrap();
                for _ in 0..5 {
                    *w.game_state.simulation_time.write() += dt;
                    frame::update(&w, &NOOP, dt);
                    let reading = if remote {
                        let p = w.player_sessions.get(&slot).unwrap().clone();
                        let body = crate::network::combat::avatar::body(&w, slot)
                            .or_else(|| w.enemies.get(&id).map(|u| u.clone()))
                            .unwrap();
                        assert_eq!(
                            (p.x, p.y, p.velocity_x, p.velocity_y),
                            (body.x, body.y, body.velocity_x, body.velocity_y)
                        );
                        [p.x, p.y, p.velocity_x, p.velocity_y]
                    } else {
                        let u = w.enemies.get(&id).unwrap();
                        [u.x, u.y, u.velocity_x, u.velocity_y]
                    };
                    if reading[2] * reading[2] + reading[3] * reading[3] > 0.00001 {
                        moving[usize::from(remote)] += 1;
                    }
                    for f in reading {
                        data.write_f(f).unwrap();
                    }
                }
            }
        }
    }
    assert_eq!(moving, [651, 170]);
    if let Some(dir) = std::env::var_os("OXIDE_WAVE_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("spawn-push.bin"), data).unwrap();
    }
}
