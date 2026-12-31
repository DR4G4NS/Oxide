//! A projector can leave work for the next update. An active suppression
//! field can keep that work queued through several saves or a replacement.
use super::*;
use crate::{
    compat_target::SimulationVersion,
    engine::msav_roundtrip::{load_msav_world_for, save_msav_world},
    network::{combat::abilities::decay, wire::persistence::tile_tests::restarted},
};
use std::sync::Arc;

const TARGET: i32 = pos(21, 9);

fn setup(version: SimulationVersion) -> (Arc<DynamicWorld>, Vec<u8>, f32) {
    let mut base = erekir_test_world();
    base.floors.fill(33);
    let native = save_msav_world(&base).unwrap();
    let w = load_msav_world_for(&native, "repair", version).unwrap();
    let (first, late) = (TOWERS[0], TOWERS[1]);
    place(&w, first, SPEC.block, 1, 1);
    place(&w, late, SPEC.block, 1, 2);
    place(&w, TARGET, 216, 1, 3);
    w.tiles.get_mut(&TARGET).unwrap().health = 10.;
    assert_eq!(accept_liquid(&w, late, SPEC.liquid, 3.), 3.);
    for _ in 0..2 {
        assert!(advance(&w, 1., &HashMap::from([(late, 1.)])));
    }
    let amount = SPEC.percent * block_health(216) / 100.;
    assert_eq!(w.tiles.get(&TARGET).unwrap().health, 10.);
    assert_eq!(
        w.game_state.extras.pending_regen.lock().get(&TARGET),
        Some(&amount)
    );
    w.heal_suppression.insert(first, 2.25);
    w.heal_suppression.insert(late, 1.5);
    (w, native, amount)
}

#[test]
fn late_repairs_and_suppression_outlive_restarts_until_the_first_ready_projector_turn() {
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let (live, native, amount) = setup(version);
        let mut loaded = restarted(&live, "deferred repair", &native);
        for (i, dt) in [0.25, 1., 0.25, 0.25, 0.5, 1.].into_iter().enumerate() {
            for w in [live.as_ref(), &loaded] {
                if i == 1 {
                    place(w, TARGET, 217, 2, 4);
                    w.tiles.get_mut(&TARGET).unwrap().health = 5.;
                }
                decay(w, dt);
                advance(w, dt, &HashMap::new());
                let hp = match i {
                    0 => 10.,
                    1 | 2 => 5.,
                    _ => 5. + amount,
                };
                assert_eq!(
                    w.tiles.get(&TARGET).unwrap().health,
                    hp,
                    "{} step {i}",
                    version.name()
                );
                assert_eq!(
                    w.game_state
                        .extras
                        .pending_regen
                        .lock()
                        .get(&TARGET)
                        .copied(),
                    (i < 3).then_some(amount),
                    "{} step {i}",
                    version.name()
                );
                assert_eq!(
                    w.heal_suppression.len(),
                    usize::from(i < 5) + usize::from(i < 3)
                );
            }
            assert_eq!(
                live.game_state.extras.destruction.lock().rand.state(),
                loaded.game_state.extras.destruction.lock().rand.state()
            );
            loaded = restarted(&loaded, "repair", &native);
        }
    }
}

#[test]
fn saved_repairs_and_suppression_are_bounded_by_the_map_and_the_original_sources() {
    use crate::network::wire::persistence::{load_tiles, tile_tests::checkpoint};
    use serde_json::{json, Value};
    use std::fs;
    for version in [SimulationVersion::Current, SimulationVersion::Previous] {
        let (w, _, _) = setup(version);
        let path = checkpoint(&w);
        let mut raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let read = |data: &Value| {
            fs::write(&path, serde_json::to_vec(data).unwrap()).unwrap();
            load_tiles(&path, Some((w.width, w.height)))
        };
        assert!(read(&raw).is_ok());
        for field in ["repairs", "suppression"] {
            let corrupt = [
                json!([[TARGET, 1.0], [TARGET, 0.]]),
                json!([[-1, 1.0]]),
                json!([[pos(w.width, 2), 1.0]]),
                json!([[pos(1, w.height), 1.0]]),
                json!([[TARGET, -0.25]]),
                json!([[TARGET, f32::MAX]]),
            ];
            assert!(raw["combat"]["healing"][field].is_array());
            for record in corrupt {
                let mut bad = raw.clone();
                bad["combat"]["healing"][field] = record;
                match read(&bad) {
                    Ok(_) => panic!("accepted corrupted {field}"),
                    Err(e) => assert_eq!(e.to_string(), "invalid building healing checkpoint"),
                }
            }
        }
        // The largest field lasts 900 ticks plus the final inclusive tick.
        raw["combat"]["healing"]["suppression"] = json!([[TOWERS[0], 901.], [TOWERS[1], 0.]]);
        assert!(read(&raw).is_ok());
        raw["combat"]["healing"]["suppression"][0][1] = json!(901.25);
        assert!(read(&raw).is_err());
        raw["combat"].as_object_mut().unwrap().remove("healing");
        assert!(read(&raw).is_ok());
        fs::remove_file(path).unwrap();
    }
}
