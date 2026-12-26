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
    delta_ticks: f32,
) -> bool {
    let carriers: Vec<_> = world
        .unit_orders
        .iter()
        .filter(|order| {
            matches!(order.command, 6..=9) && !unit_is_player_controlled(world, order.unit_id)
        })
        .map(|order| (order.unit_id, order.clone()))
        .collect();
    let mut changed = false;

    for (carrier_id, order) in carriers {
        if order.command == 9 && order.payload_cooldown > 0.0 {
            if let Some(mut live_order) = world.unit_orders.get_mut(&carrier_id) {
                live_order.payload_cooldown =
                    (live_order.payload_cooldown - delta_ticks.max(0.0)).max(0.0);
            }
        }
        let Some(carrier) = world.enemies.get(&carrier_id).map(|unit| unit.clone()) else {
            continue;
        };
        if payload_capacity(carrier.unit_type) <= 0.0 {
            continue;
        }
        let at_target = order
            .target_x
            .zip(order.target_y)
            .is_none_or(|(x, y)| (x - carrier.x).hypot(y - carrier.y) <= 10.0);
        let cooldown_ready = world
            .unit_orders
            .get(&carrier_id)
            .is_none_or(|order| order.payload_cooldown <= 0.0);
        if order.command == 8
            || (order.command == 9 && !carrier.payloads.is_empty() && at_target && cooldown_ready)
        {
            let Some(payload) = carrier.payloads.last().cloned() else {
                continue;
            };
            let mut placement_changes = None;
            let dropped = if insert_into_payload_conveyor(world, &carrier, payload.clone()) {
                true
            } else {
                match payload {
                    CarriedPayload::Unit(payload) => {
                        crate::network::economy::payload::drop_passenger(world, &carrier, payload)
                    }
                    CarriedPayload::Build(build) => {
                        placement_changes = drop_carried_build(world, &carrier, build);
                        placement_changes.is_some()
                    }
                }
            };
            if !dropped {
                continue;
            }
            if let Some(mut live) = world.enemies.get_mut(&carrier_id) {
                live.payloads.pop();
            }
            if let Ok(frame) = encode_payload_dropped_frame(carrier_id, carrier.x, carrier.y) {
                out.broadcast(frame);
            }
            if let Some(changes) = placement_changes {
                let actor_id = world
                    .player_sessions
                    .iter()
                    .next()
                    .map(|session| session.id)
                    .unwrap_or(1);
                let _ = broadcast_placement_power_configs(out, actor_id, &changes);
            }
            if order.command == 9
                && world
                    .enemies
                    .get(&carrier_id)
                    .is_some_and(|unit| unit.payloads.is_empty())
            {
                if let Some(mut live_order) = world.unit_orders.get_mut(&carrier_id) {
                    live_order.payload_cooldown = 60.0;
                }
                advance_unit_order(world, carrier_id);
            }
            changed = true;
            continue;
        }

        if let (Some(target_x), Some(target_y)) = (order.target_x, order.target_y) {
            let distance = (target_x - carrier.x).hypot(target_y - carrier.y);
            let stop = if order.command == 7 { 1.0 } else { 10.0 };
            if distance > stop {
                if let Some(mut live) = world.enemies.get_mut(&carrier_id) {
                    let speed = effective_unit_speed(&live);
                    let step = (speed * delta_ticks.max(0.0)).min(distance - stop);
                    live.velocity_x = (target_x - carrier.x) / distance * speed;
                    live.velocity_y = (target_y - carrier.y) / distance * speed;
                    live.x += (target_x - carrier.x) / distance * step;
                    live.y += (target_y - carrier.y) / distance * step;
                    live.rotation = (target_y - carrier.y)
                        .atan2(target_x - carrier.x)
                        .to_degrees();
                }
                changed = true;
                continue;
            }
        }
        if order.command == 9 && !cooldown_ready {
            continue;
        }

        if order.command == 7 {
            let position = if order.target_kind == 1 {
                order.target_id
            } else {
                let x = (carrier.x / 8.0).floor() as i32;
                let y = (carrier.y / 8.0).floor() as i32;
                (x << 16) | (y & 0xffff)
            };
            let Some(tile) = dynamic_at(world, position) else {
                continue;
            };
            let block_area = f32::from(crate::game::content::block_size(tile.block) * 8).powi(2);
            if tile.team != carrier.team
                || !is_pickup_payload_supported(tile.block)
                || block_area > payload_capacity(carrier.unit_type) - payload_used(&carrier) + 0.001
            {
                continue;
            }
            let Some(tile) = building_placement::detach_building_from_world(world, tile.position)
            else {
                continue;
            };
            let power = compute_power_efficiency(world);
            let mut sync = Vec::new();
            if encode_payload_build_sync(&mut sync, &tile, &power, world).is_err() {
                let _ = building_placement::attach_building_to_world(world, tile, position);
                continue;
            }
            if let Some(mut live) = world.enemies.get_mut(&carrier_id) {
                live.payloads
                    .push(CarriedPayload::Build(CarriedBuildPayload {
                        version: build_payload_version(tile.block),
                        tile: tile.clone(),
                        sync,
                    }));
            }
            if let Ok(frame) = encode_picked_build_payload_frame(carrier_id, tile.position, true) {
                out.broadcast(frame);
            }
            changed = true;
            continue;
        }

        if !matches!(order.command, 6 | 9) {
            continue;
        }

        let capacity = payload_capacity(carrier.unit_type);
        let mut used = payload_used(&carrier);
        let pickup_range = unit_hit_size(carrier.unit_type) * 2.0;
        let mut targets: Vec<_> = world
            .enemies
            .iter()
            .filter(|target| {
                target.id != carrier_id && target.team == carrier.team && target.elevation <= 0.001
            })
            .filter_map(|target| {
                let distance = (target.x - carrier.x).hypot(target.y - carrier.y);
                (distance <= pickup_range
                    && distance
                        <= unit_hit_size(target.unit_type) + unit_hit_size(carrier.unit_type))
                .then_some((distance, target.id, unit_hit_size(target.unit_type).powi(2)))
            })
            .collect();
        targets.sort_by(|left, right| left.0.total_cmp(&right.0));
        let mut picked = false;
        for (_, target_id, area) in targets {
            if used + area > capacity + 0.001 {
                continue;
            }
            let Some(target) = world.enemies.remove(&target_id).map(|(_, unit)| unit) else {
                continue;
            };
            world.unregister_unit_group(target_id);
            crate::network::units::detach_unit_control(world, target_id);
            if let Some(mut live) = world.enemies.get_mut(&carrier_id) {
                live.payloads.push(CarriedPayload::Unit(target));
            }
            if let Ok(frame) = encode_picked_unit_payload_frame(carrier_id, target_id) {
                out.broadcast(frame);
            }
            used += area;
            picked = true;
            changed = true;
            if order.command == 6 {
                break;
            }
        }
        if order.command == 9 && picked {
            if let Some(mut live_order) = world.unit_orders.get_mut(&carrier_id) {
                live_order.payload_cooldown = 60.0;
            }
            advance_unit_order(world, carrier_id);
        }
    }
    changed
}
