//! Empty construction placeholders remove themselves from the update
//! group, while the tile still identifies the building for sensors and saves.
use super::*;
use crate::network::buildings::{activity, snapshot::encode_construct_build_sync};

#[test]
fn block_turns_include_one_shot_and_active_construction_sites() {
    let mut bytes = Vec::new();
    let mut counts = [0; 3];
    for block in 5..=20 {
        for current in [0, 216] {
            for first_enabled in [false, true] {
                let w = logic_test_world("site turns");
                let position = (16 << 16) | 16;
                place(&w, position, block, 1);
                {
                    let mut t = w.tiles.get_mut(&position).unwrap();
                    t.stored_amount = current;
                    t.production_progress = 0.25;
                }
                let view = WorldView {
                    world: &w,
                    processor_pos: 0,
                    out: &NOOP,
                };
                let target = LVar::new_obj("site", LObject::Building(position));
                for tick in 0..8 {
                    let enabled = first_enabled ^ ((tick / 2) % 2 == 1);
                    w.tiles.get_mut(&position).unwrap().enabled = enabled;
                    w.game_state.simulation_time.advance(1.);
                    activity::simulate_active_buildings(&w, &NOOP, 1., &Default::default());
                    let mut t = w.tiles.get(&position).unwrap().clone();
                    let active = w
                        .game_state
                        .extras
                        .buildings
                        .lock()
                        .slot(position, t.generation)
                        .is_some();
                    bytes.write_bool(active).unwrap();
                    counts[0] += i32::from(active);
                    for sensor in [LAccess::Efficiency, LAccess::Progress, LAccess::Breaking] {
                        let SensorValue::Num(n) = view.sensor(&target, sensor) else {
                            panic!()
                        };
                        bytes.write_f(n as f32).unwrap();
                        counts[1] += i32::from(sensor == LAccess::Efficiency && n > 0.);
                    }
                    let SensorValue::Obj(LObject::Block(building)) =
                        view.sensor(&target, LAccess::Building)
                    else {
                        panic!()
                    };
                    bytes.write_s(building).unwrap();
                    if tick % 2 == 1 {
                        t.enabled = !enabled;
                        let json = serde_json::to_vec(&t).unwrap();
                        let restored: DynamicTile = serde_json::from_slice(&json).unwrap();
                        let mut snapshot = Vec::new();
                        encode_construct_build_sync(&mut snapshot, &restored).unwrap();
                        bytes.write_i(snapshot.len() as i32).unwrap();
                        bytes.extend_from_slice(&snapshot);
                        counts[2] += 1;
                    }
                }
            }
        }
    }
    assert_eq!(counts, [256, 256, 256]);
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("site-turns.bin"), bytes).unwrap();
    }
}
