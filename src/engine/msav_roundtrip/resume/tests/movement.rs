use super::{load_msav_world, prepared, save_msav_world, DynamicWorld, GameMode};
use crate::network::{
    units::{enemy_spec, integrate_unit_velocity, new_body},
    wire::persistence::tile_tests::reboot,
};
use std::{fs, path::PathBuf};

fn movement(w: &DynamicWorld) -> Vec<u8> {
    let mut records = Vec::new();
    for id in w.active_unit_ids() {
        let mut unit = w.enemies.get(&id).unwrap().clone();
        let kind = unit.unit_type;
        let delta = [0.5, 1., 1.5][kind as usize % 3];
        records.extend(id.to_be_bytes());
        records.extend(kind.to_be_bytes());
        records.extend(f32::to_be_bytes(delta));
        for _ in 0..2 {
            for val in [unit.x, unit.y, unit.velocity_x, unit.velocity_y] {
                records.extend(val.to_be_bytes());
            }
            integrate_unit_velocity(&mut unit, kind, delta);
        }
    }
    records
}

#[test]
fn serialized_unit_order_and_velocity_survive_a_checkpoint_and_the_next_movement_step() {
    let w = prepared(GameMode::Sandbox);
    // Every autonomous type and every timed missile. Detached players,
    // block units and assembler tethers are exercised by separate fixtures.
    for kind in (0..=60).chain(65..=68) {
        let mut unit = new_body(&w, enemy_spec(kind).unwrap(), 1, (480., 480.), 113., false);
        unit.velocity_x = f32::from(kind - 31) * 0.0625;
        unit.velocity_y = f32::from(35 - kind) * 0.03125;
        w.register_unit_group(unit.id);
        w.enemies.insert(unit.id, unit);
    }
    let first = w.active_unit_ids();
    assert_eq!(first.len(), 65);
    // Swap-removals change update order even when all IDs are restored.
    for index in [8, 23, 0, 41] {
        let id = first[index];
        w.unregister_unit_group(id);
        w.register_unit_group(id);
    }
    assert_ne!(first, w.active_unit_ids());
    let expected = movement(&w);
    let check = |data: &[u8], label: &str| {
        let live = load_msav_world(data, label).unwrap();
        assert_eq!(w.active_unit_ids(), live.active_unit_ids(), "{label}");
        for (i, (a, b)) in expected.iter().zip(movement(&live)).enumerate() {
            assert_eq!(*a, b, "{label} byte {i}");
        }
    };
    if let Some(dir) = std::env::var_os("OXIDE_MOTION_READBACK") {
        let bytes = fs::read(PathBuf::from(dir).join("motion-official.msav")).unwrap();
        check(&bytes, "java");
        return;
    }
    let native = save_msav_world(&w).unwrap();
    let resumed = reboot(&w, "moving units", &native);
    if let Some(dir) = std::env::var_os("OXIDE_MOTION_FIXTURES") {
        let root = PathBuf::from(dir);
        fs::write(root.join("movement.bin"), &expected).unwrap();
        fs::write(root.join("motion.msav"), &native).unwrap();
        fs::write(root.join("motion-restored.msav"), &resumed).unwrap();
    }
    check(&native, "native");
    check(&resumed, "json");
}
