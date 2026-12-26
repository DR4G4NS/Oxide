//! Payload carrier simulation: conveyors, mass drivers, loaders, constructors,
//! deconstructors, carriers.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use crate::logic::*;
use crate::network::buildings::construction::dynamic_at;
use crate::network::buildings::power as power_nodes;
use crate::network::buildings::snapshot::*;
use crate::network::buildings::snapshot::{
    angle_between, build_payload_version, encode_payload_build_sync, is_pickup_payload_supported,
};
use crate::network::combat::enemy::base_building_tombstone;
use crate::network::combat::unit_combat::{effective_unit_speed, unit_hit_size};
use crate::network::combat::*;
use crate::network::economy::payload::{
    carried_payload_requirements, decode_constructor_recipe, drop_carried_build,
    encode_payload_dropped_frame, encode_picked_build_payload_frame,
    encode_picked_unit_payload_frame, insert_into_payload_conveyor, offset_position_by,
    payload_block_accepts, payload_block_limit, payload_capacity, payload_dump_world_clear,
    payload_fits_limit, payload_used, refresh_build_payload_sync, transfer_payload_forward,
    valid_payload_mass_driver_link,
};
use crate::network::economy::spec::{
    accept_logistics_item_from, inventory_add, inventory_count, inventory_remove, inventory_total,
    offset_position, storage_capacity,
};
use crate::network::economy::*;
use crate::network::protocol::*;
use crate::network::units::controller::unit_is_player_controlled;
use crate::network::units::unit_orders::advance_unit_order;
use crate::network::units::*;
use crate::network::wire::encode::{encode_unit_spawn_payload, frame_generated_packet};
use crate::network::wire::tile_config::broadcast_placement_power_configs;
use crate::network::world::*;
use crate::state::game_state::GameState;
use dashmap::DashMap;
use tracing::{debug, error, info, warn};

use super::*;

pub fn simulate_payload_conveyors(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) -> bool {
    crate::network::buildings::payload_conveyor::advance(world, out, delta_ticks.max(0.))
}

pub fn simulate_payload_mass_drivers(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    crate::network::buildings::payload_driver::advance(world, out, delta_ticks.max(0.), power)
}

pub fn simulate_payload_loaders(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    crate::network::buildings::payload_loader::advance(world, out, delta_ticks.max(0.), power)
}

pub fn simulate_payload_constructors(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    crate::network::buildings::payload_production::construct(world, out, delta_ticks.max(0.), power)
}

pub fn simulate_payload_deconstructors(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    crate::network::buildings::payload_production::deconstruct(
        world,
        out,
        delta_ticks.max(0.),
        power,
    )
}

pub fn simulate_payload_carriers(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    dt: f32,
) -> bool {
    use crate::network::economy::payload::{pickup_nearest, pickup_underneath};
    use crate::network::units::unit_orders::waypoint;
    let mut changed = false;
    for id in world.active_unit_ids() {
        let Some(mut order) = world
            .unit_orders
            .get(&id)
            .filter(|o| matches!(o.command, 6..=9))
            .map(|o| o.clone())
        else {
            continue;
        };
        let Some(mut carrier) = world.enemies.get(&id).map(|u| u.clone()) else {
            continue;
        };
        if unit_is_player_controlled(world, id)
            || unit_bound_to_logic(world, id)
            || payload_capacity(carrier.unit_type) <= 0.
            || carrier.health <= 0.
        {
            continue;
        }
        if order.payload_cooldown > 0. {
            order.payload_cooldown = (order.payload_cooldown - dt.max(0.)).max(0.);
            if let Some(mut live) = world.unit_orders.get_mut(&id) {
                live.payload_cooldown = order.payload_cooldown;
            }
        }
        let drag = terrain_drag(world, &carrier);
        integrate_world_velocity(world, out, &mut carrier, dt, drag);
        if let Some(mut live) = world.enemies.get_mut(&id) {
            (live.x, live.y) = (carrier.x, carrier.y);
            (live.velocity_x, live.velocity_y) = (carrier.velocity_x, carrier.velocity_y);
        }
        let close = order.target_x.zip(order.target_y).is_none_or(|(x, y)| {
            let (dx, dy) = (x - carrier.x, y - carrier.y);
            dx * dx + dy * dy < 1.
        });
        match order.command {
            6 => {
                if let Some(frame) = pickup_nearest(world, id, 1.) {
                    out.broadcast(frame);
                }
            }
            7 if close => {
                if let Some(frame) = pickup_underneath(world, id, true) {
                    out.broadcast(frame);
                }
            }
            8 => {
                unload_one(world, out, &carrier);
            }
            _ => {}
        }
        let arrived = waypoint::cargo(world, carrier, &order, dt);
        if arrived {
            if order.command == 9 {
                transfer(world, out, &order);
            } else if order.target_x.is_some() || !order.queue.is_empty() {
                advance_unit_order(world, id);
            }
        }
        changed = true;
    }
    changed
}

fn unload_one(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    carrier: &EnemyUnit,
) -> bool {
    let Some(payload) = carrier.payloads.last().cloned() else {
        return false;
    };
    let mut placement_changes = None;
    if !insert_into_payload_conveyor(world, carrier, payload.clone()) {
        match payload {
            CarriedPayload::Unit(passenger) => {
                if !crate::network::economy::payload::drop_passenger(world, carrier, passenger) {
                    return false;
                }
            }
            CarriedPayload::Build(build) => {
                placement_changes = drop_carried_build(world, carrier, build);
                if placement_changes.is_none() {
                    return false;
                }
            }
        }
    }
    if let Some(mut live) = world.enemies.get_mut(&carrier.id) {
        live.payloads.pop();
    }
    if let Ok(frame) = encode_payload_dropped_frame(carrier.id, carrier.x, carrier.y) {
        out.broadcast(frame);
    }
    if let Some(changes) = placement_changes {
        let actor_id = world
            .player_sessions
            .iter()
            .next()
            .map(|s| s.id)
            .unwrap_or(1);
        let _ = broadcast_placement_power_configs(out, actor_id, &changes);
    }
    true
}

/// Stay in the same transfer phase until all cargo is released or
/// at least one passenger has boarded. The next endpoint may be
/// reached before the cooldown expires, especially on short routes.
fn transfer(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    order: &UnitOrder,
) {
    use crate::state::game_state::PayloadTransfer::{Load, Unload};
    let id = order.unit_id;
    let loaded = || {
        world
            .enemies
            .get(&id)
            .is_some_and(|u| !u.payloads.is_empty())
    };
    let initial = if loaded() { Unload } else { Load };
    let transfers = &world.game_state.extras.payload_transfers;
    let stage = *transfers.entry(id).or_insert(initial);
    if order.payload_cooldown > 0. {
        return;
    }
    match stage {
        Load => {
            while let Some(frame) = crate::network::economy::payload::pickup_nearest(world, id, 1.)
            {
                out.broadcast(frame);
            }
            if !loaded() {
                return;
            }
        }
        Unload => loop {
            let Some(carrier) = world.enemies.get(&id).map(|u| u.clone()) else {
                return;
            };
            if carrier.payloads.is_empty() {
                break;
            }
            if !unload_one(world, out, &carrier) {
                return;
            }
        },
    }
    if let Some(mut o) = world.unit_orders.get_mut(&id) {
        o.payload_cooldown = 60.;
    }
    if !order.queue.is_empty() {
        transfers.remove(&id);
        advance_unit_order(world, id);
    }
}
