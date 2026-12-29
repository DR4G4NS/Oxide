//! Weather is both an entity and a source of environmental attributes.
//! Test the effects on units and buildings in the same simulation step.
use super::super::erekir_tile;
use super::*;
use crate::network::{
    buildings::placement::after_placement, economy::generators::Run, outbound::NOOP,
    simulation::frame, units::spawn_unit_world,
};

#[test]
fn weather_impulses_precede_unit_motion_while_solar_reads_initial_light() {
    let mut trace = vec![];
    let mut totals = [0; 4];
    for weather in 0..6 {
        for kind in [0, 11, 15] {
            let mut w = erekir_test_world();
            w.floors.fill(33);
            w.core_position = -1;
            {
                let mut rules = w.wave_rules.write();
                rules.pvp = true;
                rules.waves_enabled = false;
                rules.can_game_over = false;
                rules.lighting = false;
            }
            let pos = (8 << 16) | 8;
            let mut t = erekir_tile(pos, 313, 0);
            t.occupied = vec![pos];
            w.tiles.insert(pos, t);
            after_placement(&w, pos, &[]);
            let id = spawn_unit_world(&w, kind, 1, 128., 128., 0.).unwrap();
            trace.write_i(id).unwrap();
            set(&w, weather, true);
            {
                let mut front = w.game_state.extras.weather.write();
                let entry = &mut front.entries[0];
                entry.remaining = 120.;
                entry.wind = (0.8, -0.6);
                entry.opacity = 0.625;
            }
            for tick in 1..=128 {
                *w.game_state.simulation_time.write() = 240. + tick as f32;
                {
                    let mut u = w.enemies.get_mut(&id).unwrap();
                    u.x = 128.;
                    u.y = 128.;
                    u.velocity_x = 0.;
                    u.velocity_y = 0.;
                }
                frame::update(&w, &NOOP, 1.);
                {
                    let u = w.enemies.get(&id).unwrap();
                    let status = |effect: i16| {
                        u.statuses
                            .iter()
                            .find(|s| s.effect == effect)
                            .map_or(0., |s| s.time)
                    };
                    let (wet, spores) = (status(6), status(11));
                    let a = u.status_aggregate();
                    for f in [
                        u.x,
                        u.y,
                        u.velocity_x,
                        u.velocity_y,
                        wet,
                        spores,
                        a.speed,
                        a.drag,
                    ] {
                        trace.write_f(f).unwrap();
                    }
                    totals[0] += i32::from(u.x != 128.);
                    totals[1] += i32::from(wet > 0.);
                    totals[2] += i32::from(spores > 0.);
                }
                let solar = Run::load(&w.tiles.get(&pos).unwrap()).production;
                trace.write_f(solar).unwrap();
                totals[3] += i32::from(solar < 1.);
                trace
                    .write_bool(w.game_state.extras.weather.read().active(weather))
                    .unwrap();
            }
        }
    }
    assert_eq!(totals, [1250, 384, 128, 1815]);
    if let Some(dir) = std::env::var_os("OXIDE_WEATHER_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("weather-turns.bin"), trace).unwrap();
    }
}
