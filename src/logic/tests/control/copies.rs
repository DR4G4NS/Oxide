//! ControlI object dispatch resolves a building through its native config()
//! value. Compare saved plans and orders as well as the visible selection.
use super::*;
use crate::network::{
    buildings::{dummy, unit_block},
    wire::tile_config::{apply_authorized_config, factory_plan_config, resolved_unit_factory_plan},
};

const FROM: i32 = (23 << 16) | 10;

fn dump(t: &DynamicTile) -> Vec<u8> {
    let mut bytes = Vec::new();
    if t.block == dummy::BLOCK {
        dummy::write(&mut bytes, t).unwrap();
    } else {
        unit_block::write_tail(&mut bytes, t, None).unwrap();
    }
    bytes
}

fn record(
    view: &WorldView,
    state: &mut ExecutorState,
    out: &mut Vec<u8>,
    t: DynamicTile,
    source: i16,
    input: &[u8],
) {
    out.write_s(t.block).unwrap();
    out.write_s(resolved_unit_factory_plan(t.block, &t.config).map_or(-1, |(k, _)| k))
        .unwrap();
    out.write_b(t.factory_command.unwrap_or(255)).unwrap();
    out.write_s(source).unwrap();
    out.write_i(input.len() as i32).unwrap();
    out.extend_from_slice(input);
    let arg = if source == 0 {
        LObject::UnitType(i16::from_be_bytes([input[2], input[3]]))
    } else {
        let original = DynamicTile {
            position: FROM,
            ..building(source)
        };
        view.world.tiles.insert(FROM, original.clone());
        if input != [0] {
            apply_authorized_config(view.world, &original, input);
        }
        LObject::Building(FROM)
    };
    view.world.tiles.insert(POS, t);
    bind(state, "arg", LVar::new_obj("", arg));
    state.counter = 0;
    state.run_tick(Some(view), 1);
    let updated = view.world.tiles.get(&POS).unwrap().clone();
    let bytes = dump(&updated);
    let mut restored = building(updated.block);
    if updated.block == dummy::BLOCK {
        dummy::read(&mut restored, &bytes).unwrap();
    } else {
        unit_block::read_tail(&mut restored, &bytes, &Default::default()).unwrap();
    }
    assert_eq!(dump(&restored), bytes);
    out.write_i(bytes.len() as i32).unwrap();
    out.extend_from_slice(&bytes);
}

fn dummy_input(k: i32) -> Vec<u8> {
    let mut bytes = vec![21, 0, 5];
    for word in [
        k % 2,
        (k / 2) % 2,
        k * 31,
        16 + k,
        (5.5 + k as f32).to_bits() as i32,
    ] {
        bytes.write_i(word).unwrap();
    }
    bytes
}

pub(super) fn append(view: &WorldView, out: &mut Vec<u8>) {
    let mut s = state("control config target arg 0 0 0");
    bind(&mut s, "target", LVar::new_obj("", LObject::Building(POS)));
    let mut inputs = Vec::new();
    for id in 0..crate::game::unit_types::UNIT_COUNT as u8 {
        inputs.push((0, vec![5, 6, 0, id]));
    }
    for id in 0..10 {
        inputs.push((380, vec![5, 16, 0, id]));
    }
    inputs.push((380, vec![0]));
    for plan in -1..=2 {
        inputs.push((377, factory_plan_config(plan)));
    }
    for color in [-1, 0, 1, 2, 3, 255, 16711935] {
        let mut input = vec![1];
        input.write_i(color).unwrap();
        inputs.push((420, input));
    }
    for unit in [0, 1, 15, 25] {
        inputs.push((416, vec![5, 6, 0, unit]));
    }
    for block in (377..=379).chain(386..=388) {
        for before in if block < 386 { -1..=1 } else { 0..=0 } {
            for command in (0..10u8).map(Some).chain([None]) {
                let t = DynamicTile {
                    config: factory_plan_config(before),
                    factory_command: command,
                    production_progress: 12.5,
                    ..building(block)
                };
                for (source, input) in &inputs {
                    record(view, &mut s, out, t.clone(), *source, input);
                }
            }
        }
    }
    for k in 1..=16 {
        let mut target = building(dummy::BLOCK);
        dummy::configure(&mut target, 2, &dummy_input(0));
        record(view, &mut s, out, target, dummy::BLOCK, &dummy_input(k));
    }
    out.write_s(-1).unwrap();
}

#[test]
fn factory_choices_preserve_supported_orders_and_discard_illegal_saved_indices() {
    use crate::network::wire::tile_config::{apply_live_config, configured_unit_command};
    let (world, _) = ubind_world(1);
    let factory = DynamicTile {
        config: factory_plan_config(0),
        factory_command: Some(4),
        production_progress: 12.5,
        ..building(378)
    };
    world.tiles.insert(POS, factory.clone());
    let check = |request: &[u8], plan, order, progress| {
        let before = world.tiles.get(&POS).unwrap().clone();
        apply_live_config(&world, &before, request);
        let t = world.tiles.get(&POS).unwrap().clone();
        assert_eq!(
            resolved_unit_factory_plan(t.block, &t.config).map(|p| p.0),
            plan
        );
        assert_eq!(configured_unit_command(&t), order);
        assert_eq!(t.production_progress, progress);
        if plan.is_none() {
            assert_eq!(t.config, factory_plan_config(-1));
        }
    };
    // Mono and Mega both accept mine. The air factory only builds Mono.
    check(&[5, 6, 0, 20], Some(1), Some(4), 0.);
    world.tiles.get_mut(&POS).unwrap().production_progress = 5.;
    check(&[5, 6, 0, 20], Some(1), Some(4), 5.);
    check(&[5, 6, 0, 22], None, Some(4), 0.);
    world.tiles.get_mut(&POS).unwrap().production_progress = 2.;
    // The type already resolves to -1. An out-of-range index is compared
    // before clamping, even if deselected.
    check(&[5, 6, 0, 0], None, Some(4), 2.);
    check(&factory_plan_config(-1), None, Some(4), 2.);
    check(&factory_plan_config(2), None, None, 0.);
    world.tiles.insert(POS, factory.clone());
    for bad in [
        &[5, 6, 255, 255][..],
        &[1, 0, 0, 0][..],
        &[5, 6, 0, 0, 1][..],
    ] {
        assert!(!apply_live_config(&world, &factory, bad));
    }
    assert_eq!(dump(&world.tiles.get(&POS).unwrap()), dump(&factory));
}
