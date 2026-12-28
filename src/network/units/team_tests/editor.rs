//! Use the same simulation step as a live server with Rules.editor changed
//! in place. A passive object and a player keep different update schedules.
use super::*;
use crate::{
    logic::LogicContainer,
    network::{
        combat::spawn_projectile,
        outbound::NOOP,
        simulation::frame,
        units::authority_tests::{session, unit},
        world::ControlledUnit,
    },
};
use std::sync::atomic::Ordering;

const fn at(x: i32, y: i32) -> i32 {
    (x << 16) | y
}

fn setup() -> DynamicWorld {
    let mut world = authority_world();
    world.floors.fill(33);
    {
        let mut rules = world.wave_rules.write();
        rules.can_game_over = false;
        rules.waves_enabled = true;
        rules.wave_timer = true;
        rules.wait_enemies = false;
        rules.win_wave = 0;
        rules.core_incinerates = false;
    }
    *world.game_state.wave_time.write() = 900.;
    world.game_state.wave.store(3, Ordering::Relaxed);
    for (x, y, block) in [
        (20, 20, 339),
        (9, 10, 412),
        (10, 10, 345),
        (24, 8, 410),
        (25, 8, 306),
        (26, 25, 443),
    ] {
        place(&world, at(x, y), block, 1);
    }
    world.tiles.get_mut(&at(9, 10)).unwrap().config = vec![5, 0, 0, 0];
    world.tiles.get_mut(&at(26, 25)).unwrap().config = LogicContainer {
        source: "op add counter counter 1\nend".into(),
        ..Default::default()
    }
    .compress()
    .unwrap();
    for (id, x) in [(71, 8), (72, 18)] {
        let player = id == 72;
        let mut body = unit(
            id,
            1,
            if player {
                UnitAuthority::Player { player_id: 7 }
            } else {
                UnitAuthority::DefaultAi
            },
        );
        body.x = x as f32 * 8.;
        body.y = 30. * 8.;
        body.health = 150.;
        body.apply_status(4, 900.);
        if player {
            let mut pilot = session(7);
            pilot.unit_id = id;
            pilot.controlled_unit = ControlledUnit::Standard(id);
            pilot.x = body.x;
            pilot.y = body.y;
            world.player_sessions.insert(7, pilot);
        }
        world.enemies.insert(id, body);
        world.register_unit_group(id);
    }
    world
}

#[test]
fn live_editor_freezes_autonomous_entities_while_pilots_and_clock_advance() {
    let world = setup();
    let mut trace = Vec::new();
    let mut health = std::collections::HashMap::new();
    let mut active = 0;
    let mut bullets = 0;
    let mut shot = -1;
    let mut changed = 0;
    for tick in 1..=480 {
        let editor = matches!(tick,1..=48|121..=384);
        if matches!(tick, 1 | 49 | 121 | 385) {
            world
                .wave_rules
                .write()
                .set_global_rule("editor", &serde_json::Value::Bool(editor))
                .unwrap();
        }
        if !editor {
            active += 1;
        }
        if matches!(tick, 1 | 120 | 384) {
            shot = spawn_projectile(
                &world, &NOOP, None, -1, 113, 40., 32., 215., 32., 9., 2.5, 175., 1.,
            );
        }
        if tick == 3 {
            let mut stray = unit(73, 1, UnitAuthority::DefaultAi);
            stray.spawned_by_core = true;
            stray.unit_type = 34;
            stray.x = 144.;
            stray.y = 208.;
            stray.elevation = 1.;
            world.enemies.insert(73, stray);
            world.register_unit_group(73);
        }
        let dt = world.game_state.simulation_time.advance(1.);
        let step = frame::update(&world, &NOOP, dt, &mut health);
        changed += i32::from(step.changed);
        trace.write_bool(editor).unwrap();
        trace.write_f(*world.game_state.wave_time.read()).unwrap();
        for id in [71, 72] {
            trace
                .write_f(world.enemies.get(&id).unwrap().status_duration)
                .unwrap();
        }
        trace.write_bool(world.enemies.contains_key(&73)).unwrap();
        let stock = world
            .tiles
            .get(&at(10, 10))
            .unwrap()
            .inventory
            .iter()
            .find(|r| r.0 == 0)
            .map_or(0, |r| r.1);
        trace.write_i(stock).unwrap();
        trace
            .write_f(world.tiles.get(&at(25, 8)).unwrap().power_stored)
            .unwrap();
        let count = world.logic_executors.get(&at(26, 25)).map_or(0., |s| {
            s.vars[s.program.var_index("counter").unwrap()].num()
        });
        trace.write_i(count as i32).unwrap();
        let life = world
            .projectiles
            .get(&shot)
            .map_or(-1., |p| p.remaining_ticks);
        trace.write_f(life).unwrap();
        bullets += usize::from(life >= 0.);
    }
    if let Some(path) = std::env::var_os("OXIDE_CORE_FIXTURES") {
        std::fs::write(std::path::Path::new(&path).join("editor.bin"), trace).unwrap();
    }
    assert!(changed >= active);
    assert_eq!(active, 168);
    assert!(bullets > 360);
    assert_eq!(
        world.enemies.get(&71).unwrap().status_duration,
        900. - active as f32
    );
    assert_eq!(world.enemies.get(&72).unwrap().status_duration, 420.);
}
