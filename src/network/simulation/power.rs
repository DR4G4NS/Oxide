//! Power and mass driver phases.
use crate::network::{
    buildings::reactor, combat::enemy::damage_building, wire::encode::encode_build_destroyed_frame,
    world::DynamicWorld,
};

pub fn simulate_mass_drivers(
    world: &DynamicWorld,
    delta_ticks: f32,
    power: &std::collections::HashMap<i32, f32>,
) -> bool {
    crate::network::buildings::driver::advance(world, delta_ticks, power)
}

pub fn simulate_generators(world: &DynamicWorld, delta_ticks: f32) -> bool {
    crate::network::economy::generators::run(world, &crate::network::outbound::NOOP, delta_ticks)
}

pub fn simulate_reactors_with_network(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) -> bool {
    let (mut changed, overheats) = reactor::tick(world, delta_ticks);
    changed |= simulate_impact_reactors(world, delta_ticks);

    for overheat in overheats {
        if damage_building(world, overheat.position, f32::MAX).is_some_and(|q| q.0) {
            if let Ok(frame) = encode_build_destroyed_frame(overheat.position) {
                out.broadcast(frame);
            }
            changed = true;
        }
    }
    changed
}

pub fn simulate_impact_reactors(world: &DynamicWorld, delta_ticks: f32) -> bool {
    reactor::impact(world, delta_ticks)
}
