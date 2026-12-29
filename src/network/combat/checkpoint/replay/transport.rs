//! An empty queue keeps CommandAI in its existing load or unload phase.
use super::*;
use crate::network::{
    codec::Writes, simulation::simulate_payload_carriers, units::fresh_command_order,
    world::CarriedPayload,
};

fn route(data: &mut Vec<u8>, source: &[u8], kind: i16, unload: bool) {
    let mut world = load_msav_world(source, "cargo-resume").unwrap();
    let id = spawn_unit_world(&world, kind, 1, 128., 128., 0.).unwrap();
    let passenger = spawn_unit_world(&world, 0, 1, 128., 128., 0.).unwrap();
    if unload {
        let (_, cargo) = world.enemies.remove(&passenger).unwrap();
        world.unregister_unit_group(passenger);
        world
            .enemies
            .get_mut(&id)
            .unwrap()
            .payloads
            .push(CarriedPayload::Unit(cargo));
    }
    world.unit_orders.insert(id, fresh_command_order(id, 9));
    data.write_s(kind).unwrap();
    data.write_bool(unload).unwrap();
    data.write_i(id).unwrap();
    for tick in 0..=120 {
        if tick == 1 || tick == 118 {
            world = std::sync::Arc::new(restarted(&world, "cargo-resume", source));
        }
        *world.game_state.simulation_time.write() = 1001. + tick as f32;
        simulate_payload_carriers(&world, &NOOP, 1.);
        let cargo = world.enemies.get(&id).unwrap().payloads.len();
        let order = world.unit_orders.get(&id).unwrap().clone();
        assert_eq!(
            cargo,
            usize::from(!unload),
            "type {kind} unloading={unload} t={tick}"
        );
        assert_eq!(order.payload_cooldown, 60. - (tick % 60) as f32);
        assert!(order.queue.is_empty());
        data.write_b(cargo as u8).unwrap();
        data.write_b((world.enemies.len() - 1) as u8).unwrap();
        data.write_f(order.payload_cooldown).unwrap();
    }
}

#[test]
fn looping_carriers_retain_their_phase_without_another_destination() {
    let (mut world, _) = test_world();
    world.floors.fill(33);
    let source = save_msav_world(&world).unwrap();
    let mut data = Vec::new();
    for kind in [22, 23, 24, 52, 54] {
        for unload in [false, true] {
            route(&mut data, &source, kind, unload);
        }
    }
    if let Some(dir) = std::env::var_os("OXIDE_BUILDING_FIXTURES") {
        std::fs::write(std::path::Path::new(&dir).join("cargo-restart.bin"), data).unwrap();
    }
}
