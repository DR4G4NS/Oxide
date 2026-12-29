//! Campaign units check their own team's player roster each turn, even
//! for third parties that never owned the enemy base.
use super::*;
use crate::network::{protocol::UNIT_DEATH_PACKET_ID, simulation::frame};
use std::{cell::Cell, sync::atomic::Ordering};

#[derive(Default)]
struct Deaths(Cell<u8>);
impl FrameEmit for Deaths {
    fn broadcast(&self, frame: Vec<u8>) {
        if frame[2] == UNIT_DEATH_PACKET_ID {
            self.0.set(self.0.get() + 1);
        }
    }
    fn enqueue_to(&self, _: i32, _: Vec<u8>, _: bool) -> bool {
        false
    }
    fn for_each_connection(&self, _: &mut dyn FnMut(i32)) {}
}

#[test]
fn captured_sectors_retire_unstaffed_ai_teams_during_their_own_update() {
    let mut data = Vec::new();
    let mut counts = [0; 4];
    for mode in 0..12u8 {
        for team in [1u8, 2, 3, 5] {
            for kind in [0, 3, 15, 23] {
                let mut w = authority_world();
                w.floors.fill(33);
                *w.game_state.core_health.write() = 6000.;
                w.game_state.game_over.store(mode == 6, Ordering::Relaxed);
                {
                    let mut r = w.wave_rules.write();
                    r.default_team = if mode == 7 { 3 } else { 1 };
                    r.wave_team = 2;
                    r.waves_enabled = mode == 3;
                    r.attack_mode = matches!(mode, 4 | 11);
                    r.pvp = mode == 5;
                    r.can_game_over = false;
                    r.damage_explosions = false;
                    r.unit_cap = 100;
                    r.details.sector = match mode {
                        0 => None,
                        2 | 7 | 9 => Some("erekir-36".into()),
                        _ => Some("serpulo-170".into()),
                    };
                }
                let visitor = match mode {
                    8 | 9 => team,
                    10 => 2,
                    _ => 0,
                };
                if visitor != 0 {
                    let p = test_session(88);
                    let mut profile =
                        respawn::fresh_profile(&w, visitor, p.id, p.unit_id, p.uuid.clone());
                    respawn::join_without_core(&mut profile);
                    w.players.insert(p.unit_id, profile);
                    w.player_sessions.insert(p.unit_id, p);
                }
                w.game_state.extras.destruction.lock().rand.set_seed(177);
                let id = spawn_unit_world(&w, kind, team, 168., 176., 0.).unwrap();
                let elevation = if kind >= 15 { 0.15 } else { 0. };
                w.enemies.get_mut(&id).unwrap().elevation = elevation;
                let events = Deaths::default();
                data.write_b(mode).unwrap();
                data.write_b(team).unwrap();
                data.write_s(kind).unwrap();
                data.write_i(id).unwrap();
                data.write_f(elevation).unwrap();
                for tick in 1..=12 {
                    if tick == 4 && mode == 9 {
                        w.player_sessions.clear();
                        w.players.clear();
                    }
                    if tick == 4 && mode == 11 {
                        w.wave_rules.write().can_game_over = true;
                        crate::network::simulation::outcome::check(&w, &events, Some(0));
                        assert!(!w.wave_rules.read().attack_mode);
                    }
                    *w.game_state.simulation_time.write() = 100. + tick as f32;
                    frame::update(&w, &events, 1.);
                    let falling = w
                        .game_state
                        .extras
                        .destruction
                        .lock()
                        .wrecks
                        .iter()
                        .find(|body| body.unit.id == id)
                        .map(|body| body.elevation);
                    let state = if w.enemies.contains_key(&id) {
                        0
                    } else if falling.is_some() {
                        1
                    } else {
                        2
                    };
                    counts[state] += 1;
                    data.write_b(state as u8).unwrap();
                    data.write_b(events.0.get()).unwrap();
                    data.write_f(falling.unwrap_or_default()).unwrap();
                }
                counts[3] += usize::from(events.0.get());
            }
        }
    }
    assert_eq!(counts, [1560, 272, 472, 68]);
    if let Some(dir) = std::env::var_os("OXIDE_CORE_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("occupation.bin"), data).unwrap();
    }
}
