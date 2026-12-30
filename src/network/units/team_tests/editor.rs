//! Use the same simulation step as a live server with Rules.editor changed
//! in place. A passive object and a player keep different update schedules.
use super::*;
use crate::{
    logic::LogicContainer,
    network::{
        buildings::placement,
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
        (4, 15, 412),
        (6, 15, 345),
        (10, 15, 345),
    ] {
        place(&world, at(x, y), block, 1);
    }
    world.tiles.get_mut(&at(4, 15)).unwrap().config = vec![5, 0, 0, 0];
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

const LATE: [(i32, i16); 3] = [(at(9, 15), 412), (at(5, 15), 257), (at(4, 25), 443)];

fn install(world: &DynamicWorld, replace: bool) {
    for (position, block) in LATE {
        if replace {
            placement::remove_building_from_world(world, position).unwrap();
        }
        place(world, position, block, 1);
        let config = match block {
            412 => vec![5, 0, 0, 0],
            443 => world.tiles.get(&at(26, 25)).unwrap().config.clone(),
            _ => vec![0],
        };
        let id = crate::network::world::assign_new_building_generation(world, position);
        {
            let mut t = world.tiles.get_mut(&position).unwrap();
            t.generation = id;
            t.config = config.clone();
        }
        placement::after_placement(world, position, &config);
    }
}

fn counter(world: &DynamicWorld, position: i32) -> i32 {
    world.logic_executors.get(&position).map_or(0, |s| {
        s.vars[s.program.var_index("counter").unwrap()].num() as i32
    })
}

fn stock(world: &DynamicWorld, position: i32) -> i32 {
    world
        .tiles
        .get(&position)
        .unwrap()
        .inventory
        .iter()
        .find(|r| r.0 == 0)
        .map_or(0, |r| r.1)
}

#[test]
fn live_editor_freezes_autonomous_entities_while_pilots_and_clock_advance() {
    let world = setup();
    let mut trace = Vec::new();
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
        if matches!(tick, 12 | 405) {
            install(&world, tick == 405);
        }
        if tick == 248 {
            // The membership of this instance is part of a JSON checkpoint.
            for (key, _) in LATE {
                let data = serde_json::to_vec(world.tiles.get(&key).unwrap().value()).unwrap();
                world
                    .tiles
                    .insert(key, serde_json::from_slice(&data).unwrap());
            }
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
        let step = frame::update(&world, &NOOP, dt);
        changed += i32::from(step.changed);
        trace.write_bool(editor).unwrap();
        trace.write_f(*world.game_state.wave_time.read()).unwrap();
        for id in [71, 72] {
            trace
                .write_f(world.enemies.get(&id).unwrap().status_duration)
                .unwrap();
        }
        trace.write_bool(world.enemies.contains_key(&73)).unwrap();
        trace.write_i(stock(&world, at(10, 10))).unwrap();
        trace
            .write_f(world.tiles.get(&at(25, 8)).unwrap().power_stored)
            .unwrap();
        trace.write_i(counter(&world, at(26, 25))).unwrap();
        let life = world
            .projectiles
            .get(&shot)
            .map_or(-1., |p| p.remaining_ticks);
        trace.write_f(life).unwrap();
        bullets += usize::from(life >= 0.);
        trace.write_i(stock(&world, at(10, 15))).unwrap();
        trace.write_i(counter(&world, at(4, 25))).unwrap();
        let belt = world.tiles.get(&at(5, 15)).map_or(-1, |t| {
            crate::network::economy::normalized_conveyor_items(&t).len() as i32
        });
        trace.write_i(belt).unwrap();
        trace.write_i(stock(&world, at(6, 15))).unwrap();
        if tick == 404 {
            assert_eq!(stock(&world, at(10, 15)), 0);
            assert_eq!(counter(&world, at(4, 25)), 0);
            assert_eq!(belt, 3);
            assert_eq!(stock(&world, at(6, 15)), 0);
        }
    }
    assert!(stock(&world, at(10, 15)) > 0);
    assert!(counter(&world, at(4, 25)) > 0);
    assert!(stock(&world, at(6, 15)) > 0);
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

// Exercise Arc's unquoted field on the same native save, retaining
// every UTF and region length so only the key syntax changes.
fn unquoted_editor(bytes: &[u8]) -> Vec<u8> {
    use flate2::{read::ZlibDecoder, write::ZlibEncoder, Compression};
    use std::io::{Read, Write};
    let mut save = vec![];
    ZlibDecoder::new(bytes).read_to_end(&mut save).unwrap();
    let meta_size = u32::from_be_bytes(save[8..12].try_into().unwrap()) as usize;
    let tags = &mut save[12..12 + meta_size];
    let quoted = br#""editor":"#;
    let pos = tags
        .windows(quoted.len())
        .position(|s| s == quoted)
        .unwrap();
    tags[pos..pos + quoted.len()].copy_from_slice(b"editor:  ");
    let mut out = ZlibEncoder::new(Vec::new(), Compression::fast());
    out.write_all(&save).unwrap();
    out.finish().unwrap()
}

#[test]
fn editor_map_load_registers_buildings_under_the_saved_rules_before_the_host_preset() {
    use crate::engine::msav_roundtrip::{load_msav_world, save_msav_world};
    let mut world = authority_world();
    world.floors.fill(33);
    place(&world, at(20, 20), 339, 1);
    place(&world, at(10, 15), 345, 1);
    place(&world, at(26, 25), 443, 1);
    world.tiles.get_mut(&at(26, 25)).unwrap().config = LogicContainer {
        source: "op add counter counter 1\nend".into(),
        ..Default::default()
    }
    .compress()
    .unwrap();
    for editor in [false, true] {
        // Deliberately place the source under the opposite setting.
        world.wave_rules.write().editor = !editor;
        install(&world, editor);
        world.wave_rules.write().editor = editor;
        let bytes = save_msav_world(&world).unwrap();
        for (prefix, bytes) in [("arc-editor", unquoted_editor(&bytes)), ("editor", bytes)] {
            let name = format!("{prefix}-{editor}");
            let loaded = load_msav_world(&bytes, &name).unwrap();
            assert_eq!(loaded.wave_rules.read().editor, editor);
            for (position, _) in LATE {
                assert_eq!(
                    loaded.tiles.get(&position).unwrap().modifiers.editor_placed,
                    editor,
                    "{name} at {position}"
                );
            }
            loaded.wave_rules.write().editor = false;
            for _ in 0..32 {
                let dt = loaded.game_state.simulation_time.advance(1.);
                frame::update(&loaded, &NOOP, dt);
            }
            if let Some(dir) = std::env::var_os("OXIDE_CORE_FIXTURES") {
                let path = std::path::Path::new(&dir);
                std::fs::write(path.join(format!("{name}.msav")), bytes).unwrap();
                let mut readings = Vec::new();
                readings.write_i(stock(&loaded, at(10, 15))).unwrap();
                readings.write_i(counter(&loaded, at(4, 25))).unwrap();
                std::fs::write(path.join(format!("{name}.bin")), readings).unwrap();
            }
            assert_eq!(stock(&loaded, at(10, 15)) > 0, !editor);
            assert_eq!(counter(&loaded, at(4, 25)) > 0, !editor);
        }
    }
}
