use super::*;
use crate::{
    engine::msav_roundtrip::{load_msav_world, save_msav_world},
    state::clock::ClockValue,
};

#[test]
fn checkpoints_retain_elapsed_and_capped_time_across_pauses_and_long_frames() {
    let (world, _, _, _) = legacy_weapons_test_world();
    let state = &world.game_state;
    *state.simulation_time.write() = 0.;
    state.simulation_time.advance(0.125);
    state.simulation_time.advance(10.5);
    state.simulation_time.advance(0.);
    let clock = ClockValue {
        tick: 10.625,
        timers: 4.125,
    };
    assert_eq!(state.simulation_time.snapshot(), clock);
    assert_eq!(
        checkpoint_roundtrip(&world, "clocks").simulation_time,
        Some(clock)
    );

    // SaveVersion.readMeta restores the rounded elapsed tick. Native
    // imports into a new server begin with a fresh process timer.
    state.simulation_time.advance(0.1);
    let start = f64::from(state.simulation_time.tick() as f32);
    let native = load_msav_world(&save_msav_world(&world).unwrap(), "clock").unwrap();
    assert_eq!(
        native.game_state.simulation_time.snapshot(),
        ClockValue {
            tick: start,
            timers: 0.
        }
    );

    let path = std::env::temp_dir().join(format!("oxide-clock-legacy-{}.json", std::process::id()));
    let saved = crate::network::wire::persistence::snapshot_persisted_world(
        &world.tiles,
        state,
        &world.enemies,
        &world.base_buildings,
        &world.player_profiles,
        &world.building_commands,
        &world.unit_orders,
        &world.team_build_plans.read(),
        &world,
        &world.logic_flags,
        &world.puddles,
        String::new(),
    );
    let mut json = serde_json::to_value(saved).unwrap();
    let load = |value: &serde_json::Value| {
        std::fs::write(&path, serde_json::to_vec(value).unwrap()).unwrap();
        load_tiles(&path, Some((world.width, world.height)))
    };
    for time in [11., -0.1] {
        json["timer_time"] = serde_json::json!(time);
        assert!(load(&json).is_err());
    }
    json["timer_time"] = serde_json::json!(3.);
    json["carried_timer_time"] = serde_json::json!(12.5);
    assert!(load(&json).is_err(), "two interval clocks");
    json.as_object_mut().unwrap().remove("timer_time");
    let tick = state.simulation_time.tick();
    assert_eq!(
        load(&json).unwrap().simulation_time,
        Some(ClockValue { tick, timers: 12.5 })
    );
    for time in [tick, 0., -1., f64::MAX] {
        json["carried_timer_time"] = serde_json::json!(time);
        assert!(load(&json).is_err());
    }
    json.as_object_mut().unwrap().remove("carried_timer_time");
    assert_eq!(
        load(&json).unwrap().simulation_time,
        Some(ClockValue { tick, timers: tick })
    );
    json.as_object_mut().unwrap().remove("simulation_time");
    assert_eq!(
        load(&json).unwrap().simulation_time,
        Some(ClockValue {
            tick: 0.,
            timers: 0.
        })
    );
    std::fs::remove_file(path).unwrap();
}
