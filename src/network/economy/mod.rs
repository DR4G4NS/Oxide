//! Economy simulation: logistics, liquids, factories, reconstructors,
//! menders, projectors, power network.

use crate::network::buildings::construction::{block_footprint, dynamic_at};
use crate::network::buildings::snapshot::{
    dynamic_tile_health, encode_conveyor_sync, encode_dynamic_tile_sync,
    is_batch_snapshot_supported,
};
use crate::network::codec::Writes;
use crate::network::combat::enemy::{apply_enemy_support_abilities, damage_building};
use crate::network::combat::unit_combat::effective_unit_speed;
use crate::network::combat::*;
use crate::network::decoders::apply_set_unit_command;
use crate::network::protocol::*;
use crate::network::units::mining::heal_building_for_team;
use crate::network::units::*;
use crate::network::wire::client_snapshot::raw_mine_result;
use crate::network::wire::encode::{encode_build_destroyed_frame, frame_generated_packet};
use crate::network::wire::tile_config::{configured_unit_command, unit_factory_plan};
use crate::network::world::*;
use dashmap::DashMap;
use std::collections::{HashMap, HashSet};
use std::io::Error;
use std::sync::atomic::Ordering;
use tracing::{debug, info, warn};

/// Official `Conveyor.itemSpace` and `Conveyor.capacity` (158.1).
pub(crate) const CONVEYOR_ITEM_SPACE: f32 = 0.4;
use crate::network::buildings::conveyor::CAPACITY as CONVEYOR_CAPACITY;

/// Memory cell (435) / memory bank (436) capacity, from Blocks.java
/// (memory-cell memoryCapacity=64, memory-bank memoryCapacity=512, size 2).
pub(crate) mod inventory;
pub(crate) use inventory::{has_requirements, items_for_team, items_for_team_mut, TeamItemsMut};
pub(crate) mod spec;
pub(crate) use spec::{
    accept_logistics_item, accept_logistics_item_from, angle_near, configured_item,
    configured_link, dominant_drill_ore, drill_parameters, factory_recipe, generator_fuel,
    inventory_add, inventory_count, inventory_remove, inventory_total, item_transport_speed,
    move_toward_angle, offset_position, simulate_junctions, simulate_reactors, simulate_unloaders,
    storage_capacity, storage_linked_to_core, valid_bridge_link, valid_mass_driver_link,
    FactoryRecipe,
};

pub(crate) mod payload;
pub(crate) use payload::{
    apply_request_build_payload, apply_request_drop_payload, apply_request_unit_payload,
    building_can_pickup, building_center, carried_payload_requirements, constructor_item_capacity,
    decode_constructor_recipe, drop_carried_build, drop_carried_build_at,
    encode_payload_dropped_frame, encode_picked_build_payload_frame,
    encode_picked_unit_payload_frame, insert_into_payload_conveyor, is_unit_payload_block,
    logic_unit_drop_payload, logic_unit_pickup_building, logic_unit_pickup_unit,
    offset_position_by, payload_block_accepts, payload_block_limit, payload_capacity,
    payload_carrier, payload_dump_world_clear, payload_fits_limit, payload_unit_drop_jitter,
    payload_used, payload_used_of, player_is_dead, refresh_build_payload_sync,
    transfer_payload_forward, unit_block_pay_rotation, unit_block_pay_vector,
    valid_payload_mass_driver_link,
};

mod transport;
#[cfg(test)]
pub(crate) use transport::simulate_logistics;
pub(crate) use transport::{
    accept_plain_conveyor_item, aligned_conveyor_next_max, conveyor_accept_minitem,
    conveyor_facing_edge, conveyor_rotates, conveyor_side_insert_index, is_plain_conveyor,
    normalized_conveyor_items, routed_transport, sanitize_conveyor_queue, tile_relative_to,
    update_transport,
};

pub(crate) mod active;
mod attributes;
pub(crate) use attributes::sample_environment;
pub(crate) mod crafting;
pub(crate) mod disposal;
pub(crate) mod drilling;
mod fires;
pub(crate) mod generators;
pub(crate) mod pumps;
pub(crate) mod separation;
#[cfg(test)]
pub(crate) use fires::simulate_fires;
pub(crate) use fires::update_fire;
pub(crate) mod liquids;
pub(crate) use liquids::{
    accept_liquid, accept_liquid_from, aligned_direction, base_block_at, dump_liquid_offer,
    floor_liquid_drop, is_conduit, is_liquid_bridge, is_liquid_junction, is_liquid_router, is_pump,
    liquid_capacity, memory_capacity, puddle_spread_passable, pump_floor_liquid,
    resolve_liquid_destination, same_liquid_amount, set_crafter_liquid, tile_block_at,
    tile_has_building, unit_receives_puddle_effect,
};
#[cfg(test)]
pub(crate) use liquids::{
    liquid_can_output, simulate_liquids, simulate_puddle_tile_effects, update_liquid_network,
};

mod factories;
#[cfg(test)]
pub(crate) use factories::{
    accepts_upgrade, simulate_factories, simulate_liquid_factories, simulate_reconstructors,
    simulate_separators, simulate_unit_factories,
};
pub(crate) use factories::{
    admit as admit_commanded_unit, apply_move_in, can_create_unit, choose_initial_plan,
    core_unit_modifier, create_unit_for_block, default_unit_command, dump_factory_output, embark,
    encode_unit_block_spawn_frame, encode_unit_despawn_frame_legacy,
    encode_unit_entered_payload_frame, entry_destination, front_accepts_payload,
    initialize_received_unit_payload, is_core_ship_type, liquid_factory_recipe, logic_enter,
    move_in_at, move_out_payload, reconstructor_item_capacity, reconstructor_recipe,
    reconstructor_upgrade, separator_spec, sharded_unit_cap, simulate_unit_payload_entries,
    spawn_factory_unit, team_unit_cap, unit_allowed_in_payloads, unit_block_consumption_ready,
    unit_factory_item_capacity, unit_factory_recipe,
};
pub(crate) use factories::{
    production::{production_before_offer, unit_power_request, unit_production_turn},
    team_unit_count,
};

pub(crate) mod projectors;
#[cfg(test)]
pub(crate) use projectors::{simulate_menders, simulate_overdrives};
pub(crate) mod doors;
pub(crate) mod loader;
pub(crate) mod regen;
mod repair;
#[cfg(test)]
pub(crate) use doors::advance as simulate_auto_doors;
pub(crate) mod stations;
pub(crate) mod strategic;
pub(crate) use regen::REGEN_PROJECTOR_BLOCK;
pub(crate) mod support;
#[cfg(test)]
pub(crate) use repair::simulate_repair_and_cargo;
pub(crate) use repair::{fly_assembler_drone, prune_tethers};
pub(crate) use support::PowerRole;
pub(crate) use support::{
    block_can_emp_boost, block_is_suppressable, building_heal_suppressed, building_time_scale,
    lerp_delta, projectile_building_hit, projectile_position, segment_intersects_circle,
    simulate_navanax_suppression, simulate_shock_mines,
};
#[cfg(test)]
pub(crate) use support::{simulate_radars, simulate_shield_walls};
pub(crate) use support::{
    CYANOGEN_LIQUID, FORCE_PROJECTOR_BLOCK, SHOCKWAVE_TOWER_BLOCK, SHOCK_MINE_BLOCK,
};

mod power;
pub(crate) use power::{
    active_cycle_item, advance_grid, beam_east_target, beam_node_spec, beam_nodes_connected,
    beam_target, calculate_power_network, compute_power_efficiency, continuous_liquid_efficiency,
    economy_is_power_node, effective_power_role, generator_efficiency, item_explosiveness,
    output_item_fits, power_component_at, power_connected, power_graph_components, power_role,
    power_role_vertices, sample_consumption, should_consume_power, snapshot_for_component,
    stored_liquid_amount, update_beam,
};
#[cfg(test)]
pub(crate) use power::{
    apply_power_diode_transfers, refresh_beam_power_links, update_power_network,
};
pub(crate) use power::{native as grid_order, rewire, Diodes};

pub(crate) mod heat;
#[cfg(test)]
pub(crate) use heat::simulate_heat_network;
pub(crate) use heat::{erekir_heat_at, update_heat_source};
pub(crate) mod assembly;
mod erekir;
pub(crate) use erekir::{
    assembler_for_module, assembler_plan, assembler_tier, beam_drill_facing, deliver_item_to,
    duct_accept_item, duct_speed, erekir_drill_spec, erekir_offset_by, is_erekir_conveyor_block,
    is_erekir_duct_block, is_erekir_turret_block, module_tier, update_assembler_module,
    wall_ore_drop,
};
#[cfg(test)]
pub(crate) use erekir::{
    simulate_erekir_assemblers, simulate_erekir_crafters, simulate_erekir_drills,
    simulate_erekir_ducts,
};

#[cfg(test)]
mod tests;
