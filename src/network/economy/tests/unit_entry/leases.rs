//! Removal for transport does not reset LogicAI. Its clock resumes on
//! release under the new entity ID, including after a JSON round trip.
use super::*;
use crate::{
    logic::{compile_for, ExecutorState, WorldView},
    network::{
        buildings::payload_conveyor, simulation::simulate_logic_control_leases,
        wire::persistence::sanitize_standalone_payload, world::logic_control,
    },
};

const LANE: i32 = (20 << 16) | 20;
const CHIP: i32 = (5 << 16) | 5;

fn program(w: &DynamicWorld, id: i32, source: &str) {
    let compiled = compile_for(source, true, true, w.game_state.simulation_version)
        .0
        .unwrap();
    let mut exec = ExecutorState::new(compiled, vec![]);
    exec.privileged = true;
    exec.bound_unit = Some(id);
    exec.run_tick(
        Some(&WorldView {
            world: w,
            processor_pos: CHIP,
            out: &NOOP,
        }),
        source.lines().count(),
    );
}

#[derive(Clone, Copy, PartialEq)]
enum Restore {
    Live,
    Json,
    Msav,
}

fn held(w: &DynamicWorld, oct: Option<i32>, restore: Restore) -> Vec<u8> {
    let mut native = vec![];
    let mut check = |p: &mut CarriedPayload| {
        if restore == Restore::Json {
            let encoded = serde_json::to_vec(&p).unwrap();
            *p = serde_json::from_slice(&encoded).unwrap();
            assert!(sanitize_standalone_payload(p, 1));
        }
        let CarriedPayload::Unit(passenger) = p else {
            panic!()
        };
        assert!(matches!(passenger.authority, UnitAuthority::Logic { .. }));
        crate::network::units::controller::write_unit_payload(&mut native, passenger).unwrap();
        if restore == Restore::Msav {
            let mut input = std::io::Cursor::new(&native[..]);
            *p = crate::engine::save_io::read_carried_payload(&mut input)
                .unwrap()
                .unwrap();
            assert_eq!(input.position(), native.len() as u64);
        }
    };
    if let Some(a) = oct {
        check(&mut w.enemies.get_mut(&a).unwrap().payloads[0]);
    } else {
        check(
            w.tiles
                .get_mut(&LANE)
                .unwrap()
                .payload
                .as_deref_mut()
                .unwrap(),
        );
    }
    native
}

fn sample(bytes: &mut Vec<u8>, w: &DynamicWorld, id: i32) -> bool {
    let body = w.enemies.get(&id).unwrap().clone();
    let UnitAuthority::Logic {
        remaining_ticks,
        processor_pos,
        ..
    } = body.authority
    else {
        bytes.write_bool(false).unwrap();
        return false;
    };
    bytes.write_bool(true).unwrap();
    bytes.write_i(processor_pos).unwrap();
    bytes.write_f(remaining_ticks).unwrap();
    let order = w
        .unit_orders
        .get(&id)
        .map(|row| row.clone())
        .unwrap_or_else(|| fresh_command_order(id, 0));
    let ai = w
        .game_state
        .extras
        .logic_controls
        .get(&id)
        .map(|row| row.clone())
        .unwrap_or_default();
    bytes
        .write_bool(order.logic_control == logic_control::APPROACH)
        .unwrap();
    bytes
        .write_bool(order.logic_control == logic_control::MOVE)
        .unwrap();
    bytes.write_f(order.target_x.unwrap_or_default()).unwrap();
    bytes.write_f(order.target_y.unwrap_or_default()).unwrap();
    bytes
        .write_f(if order.logic_control == logic_control::APPROACH {
            f32::from_bits(order.target_id as u32)
        } else {
            0.
        })
        .unwrap();
    bytes.write_bool(ai.boost).unwrap();
    bytes.write_f(ai.target_timer).unwrap();
    let focus = ai
        .aim
        .and_then(|aim| aim.target)
        .map_or((0., 0.), |target| target.point);
    bytes.write_f(focus.0).unwrap();
    bytes.write_f(focus.1).unwrap();
    bytes
        .write_bool(ai.aim.is_some_and(|aim| aim.shoot))
        .unwrap();
    true
}

fn board(w: &DynamicWorld, kind: i16, route: i16, approach: &str) -> (i32, Option<i32>) {
    let id = spawn_unit_world(w, kind, 1, 160., 160., 27.).unwrap();
    let oct = (route == 0).then(|| spawn_unit_world(w, 24, 1, 160., 160., 0.).unwrap());
    *w.game_state.simulation_time.write() = 275.;
    let board = if oct.is_some() {
        ""
    } else {
        "\nucontrol payEnter 0 0 0 0 0"
    };
    let command = format!(
        "ucontrol {approach} 13.5 21.25 4 0 0\n\
         ucontrol target 31.125 7.5 1 0 0\n\
         ucontrol boost 1 0 0 0 0{board}"
    );
    program(w, id, &command);
    if let Some(a) = oct {
        program(w, a, "ucontrol payTake 1 0 0 0 0");
    }
    assert!(!w.enemies.contains_key(&id), "boarding #{kind} via {route}");
    assert!(!w.game_state.extras.logic_controls.contains_key(&id));
    assert!(!w.unit_orders.contains_key(&id));
    (id, oct)
}

fn arrival(w: &DynamicWorld, oct: Option<i32>, replace: bool) -> (u8, i32) {
    for tick in 1..=120 {
        *w.game_state.simulation_time.write() = 275. + tick as f32;
        if tick == 3 && replace {
            w.tiles.get_mut(&CHIP).unwrap().generation += 1;
        }
        if let Some(a) = oct {
            if tick == 89 || tick == 90 {
                program(w, a, "ucontrol payDrop 0 0 0 0 0");
            }
        } else {
            payload_conveyor::advance(w, &NOOP, 1.);
        }
        let passengers = w
            .active_unit_ids()
            .into_iter()
            .filter(|&i| Some(i) != oct)
            .collect::<Vec<_>>();
        if !passengers.is_empty() {
            let [current] = passengers[..] else {
                panic!("duplicate passengers {passengers:?}")
            };
            return (tick, current);
        }
    }
    panic!("stranded passenger")
}

fn transport(kind: i16, route: i16, replace: bool, restore: Restore) -> (Vec<u8>, usize) {
    let mut w = if route == 0 {
        erekir_test_world()
    } else {
        setup(route)
    };
    w.floors.fill(33);
    let mut chip = erekir_tile(CHIP, 432, 0);
    chip.generation = if restore == Restore::Msav { 0 } else { 25 };
    w.tiles.insert(CHIP, chip);
    let action = if replace { "approach" } else { "move" };
    let (id, oct) = board(&w, kind, route, action);
    let native = held(&w, oct, restore);
    let mut bytes = Vec::new();
    bytes.write_s(kind).unwrap();
    bytes.write_s(route).unwrap();
    bytes.write_bool(replace).unwrap();
    bytes.write_bool(restore == Restore::Msav).unwrap();
    bytes.write_us(native.len() as u16).unwrap();
    bytes.extend(native);
    let (release, current) = arrival(&w, oct, replace);
    assert_ne!(id, current);
    assert_eq!(w.enemies.get(&current).unwrap().unit_type, kind);
    bytes.write_b(release).unwrap();
    let mut active = usize::from(sample(&mut bytes, &w, current));
    for step in 1..=601 {
        simulate_logic_control_leases(&w, 1.);
        if matches!(step, 1 | 2 | 40 | 41 | 42 | 599..=601) {
            active += usize::from(sample(&mut bytes, &w, current));
        }
    }
    (bytes, active)
}

#[test]
fn logic_passengers_resume_commands_until_processor_replacement_or_expiry() {
    let mut data = Vec::new();
    let mut controlled = 0;
    let mut cases = 0;
    for route in [398, 400, 0] {
        for kind in [
            0, 5, 11, 38, 43, 45, 49, 56, 15, 20, 21, 22, 35, 50, 58, 59, 60,
        ] {
            if route == 0 && crate::game::content::unit_movement(kind).flying {
                continue;
            }
            for replace in [false, true] {
                let (sample, n) = transport(kind, route, replace, Restore::Live);
                let (resumed, k) = transport(kind, route, replace, Restore::Json);
                assert_eq!(resumed, sample);
                assert_eq!(n, k);
                let (cold, c) = transport(kind, route, replace, Restore::Msav);
                controlled += n + c;
                cases += 2;
                data.extend(sample);
                data.extend(cold);
            }
        }
    }
    eprintln!("Logic passengers routes={cases} controlled={controlled}");
    assert_eq!(cases, 168);
    assert_eq!(controlled, 756);
    trace("logic-passengers.bin", data);
}

#[test]
fn passengers_recover_the_same_controller_after_a_world_checkpoint() {
    use crate::engine::msav_roundtrip::{load_msav_world, save_msav_world};
    use crate::network::wire::persistence::tile_tests::restarted;

    for route in [398, 400, 0] {
        let mut map = if route == 0 {
            erekir_test_world()
        } else {
            setup(route)
        };
        map.floors.fill(33);
        map.tiles.insert(CHIP, erekir_tile(CHIP, 432, 0));
        crate::network::buildings::construction::index_world(&mut map);
        let source = save_msav_world(&map).unwrap();
        let world = load_msav_world(&source, "passenger checkpoint").unwrap();
        let (id, oct) = board(&world, 0, route, "approach");
        let native = held(&world, oct, Restore::Live);
        let resumed = restarted(&world, "passenger checkpoint", &source);
        assert_eq!(held(&resumed, oct, Restore::Live), native);
        let mut controls = vec![];
        for w in [&world, &resumed] {
            assert!(!w.game_state.extras.logic_controls.contains_key(&id));
            let (tick, now) = arrival(w, oct, false);
            let mut result = vec![tick];
            assert!(sample(&mut result, w, now));
            simulate_logic_control_leases(w, 1.);
            assert!(sample(&mut result, w, now));
            let ai = w.game_state.extras.logic_controls.get(&now).unwrap();
            assert!(ai.boost && ai.aim.is_some_and(|aim| aim.shoot));
            controls.push(result);
        }
        assert_eq!(controls[0], controls[1]);
    }
}

#[test]
fn packed_logic_validates_work_movement_and_references_before_reuse() {
    let world = setup(398);
    world.tiles.insert(CHIP, erekir_tile(CHIP, 432, 0));
    let id = spawn_unit_world(&world, 0, 1, 160., 160., 27.).unwrap();
    program(&world,id,"ucontrol approach 13.5 21.25 4 0 0\nucontrol target 31.125 7.5 1 0 0\nucontrol payEnter 0 0 0 0 0");
    let cargo = world.tiles.get(&LANE).unwrap().payload.clone().unwrap();
    let CarriedPayload::Unit(unit) = *cargo else {
        panic!()
    };
    assert!(!unit.valid_activity(false));
    assert!(unit.valid_activity(true));
    let mut record = serde_json::to_value(&unit).unwrap();
    record["restored_activity"]["logic"]["aim"]["unit"] = 420.into();
    let read =
        |value: serde_json::Value| CarriedPayload::Unit(serde_json::from_value(value).unwrap());
    let within = |pos| pos == CHIP;
    for known in [false, true] {
        let mut passenger = read(record.clone());
        let ids = if known {
            [420].into()
        } else {
            Default::default()
        };
        assert!(passenger.resolve_passenger_logic(within, &ids));
        let CarriedPayload::Unit(body) = passenger else {
            unreachable!()
        };
        let json = serde_json::to_value(body).unwrap();
        let aim = &json["restored_activity"]["logic"]["aim"];
        assert_eq!(aim["unit"].as_i64(), known.then_some(420));
        assert_eq!(
            aim["target"],
            record["restored_activity"]["logic"]["aim"]["target"]
        );
        assert!(!aim["target"].is_null());
    }
    for (path, value) in [
        ("/restored_activity/logic/build_credit", 11),
        ("/restored_activity/logic/target_timer", 41),
        ("/stored_order/logic_control", 6),
        ("/stored_order/target_id", f32::INFINITY.to_bits() as i32),
        ("/authority/Logic/remaining_ticks", 601),
    ] {
        let mut broken = record.clone();
        *broken.pointer_mut(path).unwrap() = value.into();
        assert!(!sanitize_standalone_payload(&mut read(broken), 1), "{path}");
    }
    record["restored_activity"]["logic"]["mine_tile"] = LANE.into();
    assert!(!read(record).resolve_passenger_logic(within, &Default::default()));
}
