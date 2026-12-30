mod copies;
use super::*;
use crate::{
    game::content::{block_stats, valid_content_id},
    network::{
        buildings::{config, snapshot::encode_dynamic_tile_sync},
        codec::Writes,
        outbound::NOOP,
        world::{DynamicTile, EnemyUnit},
    },
};
const POS: i32 = (15 << 16) | 10;
fn state(script: &str) -> ExecutorState {
    let program = compile(script).unwrap();
    assert!(program
        .instructions
        .iter()
        .all(|i| !matches!(i, Instr::NoOp)));
    ExecutorState::new(program, vec![])
}

fn bind(s: &mut ExecutorState, key: &str, v: LVar) {
    let index = s.program.var_index(key).unwrap();
    s.vars[index] = v;
}

fn building(id: i16) -> DynamicTile {
    DynamicTile {
        position: POS,
        block: id,
        team: 1,
        config: vec![0],
        ..Default::default()
    }
}
fn content(kind: u8, id: i16) -> LObject {
    match kind {
        0 => LObject::Item(id),
        1 => LObject::Block(id),
        4 => LObject::Liquid(id),
        6 => LObject::UnitType(id),
        15 => LObject::Team(id as u8),
        _ => LObject::Null,
    }
}
fn reading(out: &mut Vec<u8>, s: &ExecutorState) {
    let result = &s.vars[s.program.var_index("got").unwrap()];
    assert!(result.isobj);
    let (kind, id) = match result.objval {
        LObject::Null => (255, -1),
        LObject::Item(id) => (0, id),
        LObject::Block(id) => (1, id),
        LObject::Liquid(id) => (4, id),
        LObject::UnitType(id) => (6, id),
        _ => panic!("unexpected config {:?}", result.objval),
    };
    out.write_b(kind).unwrap();
    out.write_s(id).unwrap();
}

fn actions(view: &WorldView, out: &mut Vec<u8>) {
    let mut s = state("control config target arg 0 0 0\nsensor got target @config");
    bind(&mut s, "target", LVar::new_obj("", LObject::Building(POS)));
    let world = view.world;
    let ids: Vec<_> = (0..447)
        .filter(|&b| block_stats(b).logic_config != 0)
        .collect();
    assert_eq!(ids.len(), 21);
    for planet in ["serpulo", "erekir", "sun"] {
        world.wave_rules.write().planet = planet.into();
        out.write_i(world.wave_rules.read().env).unwrap();
        for &b in &ids {
            out.write_s(b).unwrap();
            world.tiles.insert(POS, building(b));
            for kind in [0, 4, 1, 6, 255] {
                let count = if kind == 255 {
                    1
                } else {
                    (0..).take_while(|&id| valid_content_id(kind, id)).count()
                };
                for id in 0..count as i16 {
                    bind(&mut s, "arg", LVar::new_obj("", content(kind, id)));
                    s.counter = 0;
                    s.run_tick(Some(view), 2);
                    reading(out, &s);
                }
            }
            let t = world.tiles.get(&POS).unwrap().clone();
            assert!(t.valid_building_data());
            if b == 416 || b == 412 || b == 414 {
                assert_eq!(t.config, [0]);
            }
        }
    }
}

fn numbers(view: &WorldView, out: &mut Vec<u8>) {
    let mut s = state("control config target arg 0 0 0\nsensor got target @rotation");
    bind(&mut s, "target", LVar::new_obj("", LObject::Building(POS)));
    for block in [399, 401, 264, 377] {
        view.world.tiles.insert(POS, building(block));
        for value in [
            -77., -9.9, -4., -3., -2., -1., -0.1, 0., 1., 2., 3., 4., 259., 1e20,
        ] {
            bind(&mut s, "arg", LVar::new_num("", value));
            s.counter = 0;
            s.run_tick(Some(view), 2);
            out.write_d(value).unwrap();
            out.write_b(var_num(&s, "got") as u8).unwrap();
        }
    }
}

fn colors(view: &WorldView, out: &mut Vec<u8>) {
    let mut s = state("control color target packed 0 0 0\nsensor got target @color");
    bind(&mut s, "target", LVar::new_obj("", LObject::Building(POS)));
    for block in [420, 264] {
        view.world.tiles.insert(POS, building(block));
        for j in 0..=255u32 {
            let bits = if j == 0 {
                0
            } else {
                (j << 24) | ((255 - j) << 16) | (((j * 61) % 256) << 8) | ((j * 131) % 256)
            };
            bind(
                &mut s,
                "packed",
                LVar::new_num("", f64::from_bits(u64::from(bits))),
            );
            s.counter = 0;
            s.run_tick(Some(view), 2);
            out.write_i(bits as i32).unwrap();
            let observed = var_num(&s, "got").to_bits() as i32;
            out.write_i(observed).unwrap();
            if block == 420 {
                assert_eq!(observed, bits as i32);
                let t = view.world.tiles.get(&POS).unwrap().clone();
                let mut body = vec![];
                encode_dynamic_tile_sync(&mut body, &t, &Default::default(), Some(view.world))
                    .unwrap();
                assert!(body.ends_with(&bits.to_be_bytes()));
            }
        }
    }
    for (kind, count) in [(0, 22), (1, 447), (4, 11), (15, 256)] {
        for id in 0..count {
            let target = LVar::new_obj("", content(kind, id));
            let SensorValue::Num(v) = view.sensor(&target, LAccess::Color) else {
                panic!("missing color {kind} {id}")
            };
            out.write_d(v).unwrap();
        }
    }
}

fn doors(view: &WorldView, out: &mut Vec<u8>) {
    let mut s = state("control enabled target arg 0 0 0\nsensor got target @enabled");
    bind(&mut s, "target", LVar::new_obj("", LObject::Building(POS)));
    for b in [228, 229, 239, 431, 264] {
        view.world.tiles.insert(POS, building(b));
        for tick in 1..=480 {
            let value = [0., 1., 1e-7, 0.0000011, -0.3, 0., 0., 1.][(tick / 24) % 8];
            *view.world.game_state.simulation_time.write() = tick as f32;
            bind(&mut s, "arg", LVar::new_num("", value));
            s.counter = 0;
            s.run_tick(Some(view), 2);
            out.write_d(value).unwrap();
            out.write_bool(view.world.tiles.get(&POS).unwrap().enabled)
                .unwrap();
            out.write_bool(var_num(&s, "got") != 0.).unwrap();
        }
    }
}

#[test]
fn logic_control_settings_are_typed_and_readable_after_execution() {
    let (world, processor_pos) = ubind_world(1);
    world.wave_rules.write().infinite_resources = true;
    let view = WorldView {
        world: &world,
        processor_pos,
        out: &NOOP,
    };
    let mut data = vec![];
    actions(&view, &mut data);
    numbers(&view, &mut data);
    colors(&view, &mut data);
    doors(&view, &mut data);
    commands(&view, &mut data);
    copies::append(&view, &mut data);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("logic-settings.bin"), data).unwrap();
    }
}

#[test]
fn logic_control_settings_respect_ownership_copy_and_shared_door_timer() {
    let (world, processor_pos) = ubind_world(1);
    let view = WorldView {
        world: &world,
        processor_pos,
        out: &NOOP,
    };
    let other = POS + 1;
    let arg = LVar::new_obj("", LObject::Item(3));
    let target = LVar::new_obj("", LObject::Building(POS));
    world.tiles.insert(
        POS,
        DynamicTile {
            team: 2,
            ..building(264)
        },
    );
    view.control_config(&target, &arg, false);
    assert_eq!(world.tiles.get(&POS).unwrap().config, [0]);
    view.control_config(&target, &arg, true);
    let copied = LVar::new_obj("", LObject::Building(other));
    world.tiles.insert(
        other,
        DynamicTile {
            position: other,
            ..building(270)
        },
    );
    view.control_config(&copied, &target, false);
    assert_eq!(
        config::selected_item(&world.tiles.get(&other).unwrap().config),
        Some(Some(3))
    );
    world.tiles.insert(POS, building(228));
    world.tiles.insert(
        other,
        DynamicTile {
            position: other,
            ..building(228)
        },
    );
    let on = LVar::new_num("", 1.);
    let off = LVar::new_num("", 0.);
    *world.game_state.simulation_time.write() = 80.;
    view.control_enabled(&target, &on, false);
    assert!(world.tiles.get(&other).unwrap().door_open);
    *world.game_state.simulation_time.write() = 159.;
    view.control_enabled(&copied, &off, false);
    assert!(world.tiles.get(&other).unwrap().door_open);
    world.enemies.insert(
        10,
        EnemyUnit {
            id: 10,
            unit_type: 0,
            x: 120.,
            y: 88.,
            ..Default::default()
        },
    );
    *world.game_state.simulation_time.write() = 160.;
    view.control_enabled(&copied, &off, false);
    assert!(world.tiles.get(&other).unwrap().door_open);
    world.enemies.get_mut(&10).unwrap().elevation = 0.001;
    view.control_enabled(&copied, &off, false);
    assert!(!world.tiles.get(&POS).unwrap().door_open);
    assert!(!world.tiles.get(&other).unwrap().door_open);
}

fn commands(view: &WorldView, out: &mut Vec<u8>) {
    use crate::network::{
        buildings::unit_block,
        wire::tile_config::{apply_authorized_config, configured_unit_command, valid_tile_config},
    };
    for id in (377..=383).chain(386..=392) {
        let mut t = building(id);
        view.world.tiles.insert(POS, t.clone());
        assert!(!valid_tile_config(id, &[23, 0, 10]));
        for command in (0..10u8).map(Some).chain([None]) {
            let config = command.map_or_else(|| vec![0], |id| vec![23, 0, id]);
            assert!(apply_authorized_config(view.world, &t, &config));
            t = view.world.tiles.get(&POS).unwrap().clone();
            assert_eq!(configured_unit_command(&t), command);
            let mut tail = vec![];
            unit_block::write_tail(&mut tail, &t, Some(view.world)).unwrap();
            let mut restored = building(id);
            unit_block::read_tail(&mut restored, &tail, &Default::default()).unwrap();
            assert_eq!(configured_unit_command(&restored), command);
            out.write_i(tail.len() as i32).unwrap();
            out.extend_from_slice(&tail);
        }
    }
}
