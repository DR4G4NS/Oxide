use super::{test_world, Writes};
use crate::network::{
    outbound::capture::CapturedPackets, simulation::frame, units::spawn_unit_world,
};

/// Cross the shore with empty and almost full drowning meters. Both
/// reliable calls must be present by the end of a fatal turn.
#[test]
fn water_contact_updates_the_shared_random_stream_on_each_turn() {
    let mut data = Vec::new();
    let mut counts = [0; 3];
    for kind in [0, 3, 4, 5, 10, 11, 38, 49] {
        for floor in [21, 28, 29, 33] {
            for mode in 0..4u8 {
                let (mut w, _) = test_world();
                let out = CapturedPackets::default();
                w.core_position = -1;
                for y in 0..40 {
                    for x in 0..40 {
                        w.floors[y * 40 + x] = if x >= 16 || mode == 0 { floor } else { 33 };
                    }
                }
                {
                    let mut r = w.wave_rules.write();
                    r.waves_enabled = false;
                    r.pvp = true;
                    r.damage_explosions = false;
                    r.unit_cap = 100;
                }
                w.game_state.extras.destruction.lock().rand.set_seed(678);
                let start = if mode == 1 { 112. } else { 144. };
                let id = spawn_unit_world(&w, kind, 1, start, 128., 0.).unwrap();
                let initial = if mode >= 2 { 0.994 } else { 0. };
                w.enemies.get_mut(&id).unwrap().drown_progress = initial;
                data.write_s(kind).unwrap();
                data.write_s(floor).unwrap();
                data.write_b(mode).unwrap();
                data.write_i(id).unwrap();
                data.write_f(initial).unwrap();
                for t in 1..=12 {
                    *w.game_state.simulation_time.write() = 240. + t as f32;
                    let vx = match (mode, t) {
                        (1, 1..=4) | (2, 9..=12) => 8.,
                        (1, 9..=12) | (2, 1..=4) => -8.,
                        _ => 0.,
                    };
                    if let Some(mut body) = w.enemies.get_mut(&id) {
                        body.velocity_x = vx;
                    }
                    data.write_f(vx).unwrap();
                    frame::update(&w, &out, 1.);
                    let progress = w.enemies.get(&id).map_or(-1., |u| u.drown_progress);
                    assert_eq!(out.death_sequence(id), if progress < 0. { 12 } else { 0 });
                    counts[if progress < 0. {
                        2
                    } else if progress == 0. {
                        0
                    } else {
                        1
                    }] += 1;
                    data.write_f(progress).unwrap();
                    let (a, b) = w.game_state.extras.destruction.lock().rand.state();
                    data.write_l(a as i64).unwrap();
                    data.write_l(b as i64).unwrap();
                }
            }
        }
    }
    assert_eq!(counts, [331, 850, 355]);
    if let Some(dir) = std::env::var_os("OXIDE_STATUS_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("drown-turns.bin"), data).unwrap();
    }
}
