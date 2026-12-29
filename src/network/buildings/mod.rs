//! Building-domain services.
//!
//! The original port accumulated placement, TypeIO configuration and every
//! building simulation inside `network::listener`.  These modules are the
//! compatibility boundary between the wire-oriented `DynamicTile` model and
//! typed building behaviour.  Keeping that boundary explicit is important:
//! Java's `Object config`, a compressed logic payload and a serialized save
//! tail are all byte arrays, but they are not interchangeable protocols.

pub(crate) mod accelerator;
pub(crate) mod activity;
pub(crate) mod area;
pub(crate) mod base;
pub mod bridge;
pub(crate) mod buffer;
pub(crate) mod build_tower;
pub(crate) mod cargo;
pub(crate) mod construction;
#[cfg(test)]
mod construction_tests;
pub(crate) mod dummy;
pub(crate) mod health;
pub mod junction;
#[cfg(test)]
pub(crate) use construction::simulate_constructions;
pub(crate) use construction::{
    add_team_plan, apply_build_plans, base_block, base_origin, block_footprint, block_footprint_in,
    construct_block_id, consume_requirements, consume_requirements_for, consume_requirements_impl,
    dynamic_at, effective_block, effective_building_team, encode_begin_break, encode_begin_place,
    encode_begin_place_for_unit, encode_deconstruct_finish, finish_pending_break,
    finish_pending_build, is_construct_block, last_break_timing, live_team_building_count,
    network_template_with_plans, network_template_with_plans_and_rules, record_break_plan_seen,
    record_snapshot_rejected, refund_requirements, refund_requirements_for,
    refund_requirements_impl, remove_team_plan, remove_team_plan_from, reset_break_timing,
    schedule_break, schedule_build, simulate_breaks,
};
pub(crate) mod plans;
pub(crate) use plans::{
    assist_visual_plan, pause_player_build_queue, rebuild_plan, sync_unit_build_plans,
};
pub(crate) mod config;
pub mod conveyor;
pub mod data;
pub(crate) mod distribution;
pub mod driver;
pub mod duct;
pub mod landing;
pub(crate) mod logic_io;
pub mod payload;
pub mod payload_conveyor;
pub(crate) mod payload_driver;
pub(crate) mod payload_loader;
pub(crate) mod payload_production;
pub(crate) mod payload_source;
pub mod placement;
pub mod power;
pub(crate) mod processor;
pub mod projector;
pub mod puddles;
pub mod reactor;
pub mod router;
pub mod sandbox;
pub mod snapshot;
pub(crate) mod spills;
pub(crate) mod stack;
pub mod turret;
pub(crate) mod unit_block;
pub mod unloader;

#[cfg(test)]
mod body_tests;
#[cfg(test)]
mod distribution_tests;
