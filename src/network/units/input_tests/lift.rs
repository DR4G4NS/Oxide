//! Send remote client commands through the pilot and unit groups.
//! The same packet checks the height at receipt, changes the pilot's
//! boost request and can affect the weapon's next permission check.
use super::*;
use crate::{
    compat_target::SimulationVersion,
    network::{simulation::frame, units::spawn_unit_world},
};
use std::sync::atomic::Ordering;

fn route(
    data: &mut Vec<u8>,
    version: SimulationVersion,
    kind: i16,
    editor: bool,
    obstacle: bool,
) -> [usize; 6] {
    let mut w = builder_world();
    w.game_state.simulation_version = version;
    {
        let mut rules = w.wave_rules.write();
        rules.waves_enabled = false;
        rules.can_game_over = false;
        rules.editor = editor;
    }
    place(&w, CORE, 339, 1);
    if obstacle {
        place(&w, (65 << 16) | 56, 216, 1);
    }
    *w.game_state.core_items.write() = vec![500; 22];
    let id = spawn_unit_world(&w, kind, 1, 480., 445., 0.).unwrap();
    let mut p = session(7);
    p.x = 480.;
    p.y = 445.;
    p.controlled_unit = ControlledUnit::Standard(id);
    {
        let mut body = w.enemies.get_mut(&id).unwrap();
        body.authority = UnitAuthority::Player { player_id: p.id };
        body.elevation = 0.;
    }
    data.write_s(kind).unwrap();
    data.write_i(id).unwrap();
    data.write_bool(editor).unwrap();
    data.write_bool(obstacle).unwrap();
    w.game_state.extras.destruction.lock().rand.set_seed(1935);
    let mut counts = [0; 6];
    for tick in 0..384 {
        let dt = if editor {
            [0.25, 0.75, 1.25, 1.75][tick % 4]
        } else {
            1.
        };
        let phase = tick % 96;
        let packet = tick % 3 == 0 || matches!(phase, 1 | 4 | 7 | 40 | 41 | 43 | 47 | 92);
        data.write_f(dt).unwrap();
        let packet = packet || (obstacle && phase == 2);
        data.write_bool(packet).unwrap();
        if packet {
            let mut s = input(tick as i32 + 1, 216, false);
            s.snapshot_id = tick as i32 + 1;
            s.unit_id = id;
            s.dead = false;
            s.x = if obstacle && (33..57).contains(&phase) {
                520.
            } else {
                480.
            };
            s.y = 445.;
            (s.mouse_x, s.mouse_y) = (s.x + 102., 445.);
            (s.velocity_x, s.velocity_y) = (0., 0.);
            (s.rotation, s.base_rotation) = (0., 0.);
            s.boosting = phase < 40;
            s.shooting =
                !(69..=79).contains(&phase) && (!obstacle || phase >= if editor { 2 } else { 1 });
            s.plans.clear();
            s.building = false;
            apply_controlled_client_snapshot(&mut p, &s, &w, false, 50, None);
            w.player_sessions.insert(p.unit_id, p.clone());
            data.write_f(s.x).unwrap();
            data.write_bool(s.boosting).unwrap();
            data.write_bool(s.shooting).unwrap();
            counts[1] += 1;
        }
        *w.game_state.simulation_time.write() += dt;
        w.game_state
            .world_ticks
            .store((tick + 1) as u64, Ordering::Relaxed);
        frame::update(&w, &NOOP, dt);
        let u = w.enemies.get(&id).unwrap().clone();
        data.write_bool(p.boosting).unwrap();
        data.write_bool(p.shooting).unwrap();
        data.write_f(u.elevation).unwrap();
        data.write_f(u.x).unwrap();
        data.write_f(u.y).unwrap();
        counts[0] += 1;
        counts[2] += usize::from(u.elevation >= 0.09);
        counts[3] += usize::from(p.shooting);
        let guns = w.game_state.extras.weapons.get(&id).unwrap();
        data.write_b(guns.mounts.len() as u8).unwrap();
        for m in &guns.mounts {
            data.write_f(m.warmup).unwrap();
            data.write_f(m.reload).unwrap();
            data.write_i(m.shots).unwrap();
            counts[4] += 1;
            if tick == 383 {
                counts[5] += m.shots as usize;
            }
        }
    }
    counts
}

#[test]
fn pilot_lift_precedes_mounts_in_play_and_editor() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let mut data = Vec::new();
        let mut counts = [0; 6];
        for kind in 5..=8 {
            for editor in [false, true] {
                for obstacle in [false, true] {
                    let result = route(&mut data, version, kind, editor, obstacle);
                    for (sum, n) in counts.iter_mut().zip(result) {
                        *sum += n;
                    }
                }
            }
        }
        assert_eq!(
            counts,
            [6144, 2592, 4251, 1293, 13824, 137],
            "{}",
            version.name()
        );
        if let Some(dir) = std::env::var_os("OXIDE_INPUT_FIXTURES") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("pilot-lift-{}.bin", version.name())),
                data,
            )
            .unwrap();
        }
    }
}
