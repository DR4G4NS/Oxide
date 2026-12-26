//! Unit simulation: statuses, collisions, allied/controlled units,
//! assist/builder/support/mining/nav helpers.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use crate::logic::*;
use crate::network::buildings::construction::work::Site as AiConstruction;
use crate::network::buildings::construction::{
    dynamic_at, effective_block, encode_begin_place_for_unit,
};
use crate::network::buildings::plans::ai_rebuild_plan;
pub(crate) mod builder;
use crate::network::buildings::power as power_nodes;
use crate::network::buildings::snapshot::dynamic_tile_health;
use crate::network::buildings::snapshot::*;
use crate::network::combat::enemy::{base_building_at, damage_building, navigation_index};
use crate::network::combat::unit_combat::{
    boost_properties, collect_allied_weapon_fire_tick, collect_manual_weapon_fire,
    collision_position_passable, damaged_allied_building_target, effective_unit_build_speed,
    effective_unit_damage_multiplier, effective_unit_reload_delta, invalidate_navigation_for_block,
    scaled_projectile_volley, spawn_weapon_fire_for_team, unit_can_shoot, unit_collision_layer,
    AlliedWeaponFire,
};
use crate::network::combat::*;
use crate::network::economy::has_requirements;
use crate::network::economy::*;
use crate::network::protocol::*;
use crate::network::simulation::{
    simulate_enemy_statuses, simulate_logic_build, simulate_logic_fire, simulate_logic_mining,
};
use crate::network::units::controller::{controlling_player_for_unit, unit_is_player_controlled};
use crate::network::units::mining::{heal_building_for_team, nearest_mineable_ore};
use crate::network::units::unit_orders::{
    advance_unit_order, apply_ordered_unit_movement, boost_should_land_near_target,
    builder_unit_hit_size, ordered_opposing_building, unit_build_range, unit_has_stance,
    unit_logic_building, unit_logic_firing, unit_mining,
};
use crate::network::units::*;
use crate::network::wire::auth::player_team;
use crate::network::wire::client_snapshot::raw_mine_result;
use crate::network::wire::encode::{
    encode_build_destroyed_frame, encode_build_health_update_frame, frame_generated_packet,
};
use crate::network::wire::persistence::encode_construct_finish_for_unit;
use crate::network::wire::tile_config::broadcast_placement_power_configs;
use crate::network::wire::transfer::nearest_opposing_unit;
use crate::network::world::*;
use crate::state::game_state::GameState;
use dashmap::DashMap;
use tracing::{debug, error, info, warn};

use super::*;

pub fn simulate_all_unit_statuses(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) -> bool {
    simulate_enemy_statuses(world, out, delta_ticks)
}

/// Apply the previous physics frame, then sample the next one before
/// any controller has advanced its position.
pub fn simulate_unit_collisions(world: &DynamicWorld) -> bool {
    crate::network::units::physics::begin(world)
}

pub fn simulate_allied_oxynoe_repair(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    snapshot: &EnemyUnit,
    delta_ticks: f32,
) -> bool {
    if snapshot.unit_type != 31
        || unit_has_stance(world, snapshot.id, 1)
        || !unit_can_shoot(snapshot)
    {
        return false;
    }
    let Some((position, target_x, target_y)) =
        damaged_allied_building_target(world, snapshot.team, snapshot.x, snapshot.y, 61.2)
    else {
        return false;
    };
    let target = aim::Target::building(world, position, target_x, target_y);
    aim::drive(
        world,
        out,
        snapshot,
        aim::Orders::attack(target),
        delta_ticks,
    );
    true
}

pub fn simulate_allied_units(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) -> bool {
    // Snapshot first: `unit_bound_to_logic` reads `world.enemies` and must
    // not run while this map is iterated (DashMap shard deadlock).
    let mut changed = false;
    for allied_id in world.active_unit_ids() {
        let Some(mut snapshot) = world.enemies.get(&allied_id).map(|unit| unit.clone()) else {
            continue;
        };
        if snapshot.entity_class == 39
            || snapshot.health <= 0.0
            || unit_is_player_controlled(world, allied_id)
            || !(unit_bound_to_logic(world, allied_id)
                || unit_uses_command_ai(Some(world), &snapshot))
        {
            continue;
        }
        let ramming = unit_has_stance(world, allied_id, 4);
        let boosting = unit_has_stance(world, allied_id, 5) && snapshot.elevation > 0.0;
        if crate::network::units::unit_bound_to_logic(world, allied_id) {
            let now = *world.game_state.simulation_time.read();
            if crate::network::units::update_logic_controller(
                world,
                out,
                &snapshot,
                delta_ticks,
                Some(now),
            ) && !ramming
            {
                changed = true;
            }
            if let Some(moved) = world.enemies.get(&allied_id) {
                snapshot = moved.clone();
            }
            if let Some(stats) = crate::game::unit_types::unit_stats(snapshot.unit_type) {
                changed |= crate::network::units::terrain::resolve_footfalls(
                    world,
                    out,
                    allied_id,
                    snapshot.team,
                    stats,
                );
            }
            if unit_mining(world, allied_id) {
                simulate_logic_mining(world, &snapshot, delta_ticks);
                changed = true;
            }
            // Even an idle trigger must cool down and release the previous order.
            simulate_logic_fire(world, out, &snapshot, delta_ticks);
            changed |= unit_logic_firing(world, allied_id);
            if unit_logic_building(world, allied_id) {
                simulate_logic_build(world, out, &snapshot, delta_ticks);
                changed = true;
                continue;
            }
            continue;
        }
        let controller = world
            .unit_orders
            .get(&allied_id)
            .map(|o| o.command)
            .unwrap_or_else(|| default_unit_command(snapshot.unit_type));
        if matches!(controller, 2 | 3) && effective_unit_build_speed(&snapshot).is_some() {
            changed |= builder::update(world, out, &snapshot, controller, delta_ticks);
            continue;
        }
        // Steering, target selection and mounting share a single view
        // of the unit before aiming. Integrate each chassis only once.
        let combined_controller = world
            .unit_orders
            .get(&allied_id)
            .map(|o| o.command == 1 || (o.command == 0 && o.target_kind <= 2))
            .unwrap_or_else(|| default_unit_command(snapshot.unit_type) <= 1);
        // Preserve Oxide's idle Oxynoe repair behaviour. An explicit
        // destination or attack always owns the movement and weapon tick.
        if combined_controller
            && snapshot.unit_type == 31
            && !crate::network::units::unit_has_active_rts_command(world, allied_id)
            && simulate_allied_oxynoe_repair(world, out, &snapshot, delta_ticks)
        {
            changed = true;
            continue;
        }
        if combined_controller {
            changed |=
                crate::network::units::unit_orders::drive_order(world, out, &snapshot, delta_ticks);
            continue;
        }
        // Cargo commands already integrated velocity before the load/drop pass.
        let carrier_motion = world
            .unit_orders
            .get(&allied_id)
            .is_some_and(|o| matches!(o.command, 6..=9));
        let ordered_movement = carrier_motion
            || crate::network::units::unit_orders::drive_order(world, out, &snapshot, delta_ticks);
        if ordered_movement {
            changed = true;
            if let Some(current) = world.enemies.get(&allied_id) {
                snapshot = current.clone();
            } else {
                // The controller can transfer this unit into a payload building.
                continue;
            }
        }
        let command = world
            .unit_orders
            .get(&allied_id)
            .map(|order| order.command)
            .unwrap_or_else(|| default_unit_command(snapshot.unit_type));
        let hold_fire = unit_has_stance(world, allied_id, 1);
        if unit_mining(world, allied_id) && !matches!(command, 0 | 5) {
            simulate_logic_mining(world, &snapshot, delta_ticks);
            changed = true;
        }
        if unit_logic_building(world, allied_id) {
            simulate_logic_build(world, out, &snapshot, delta_ticks);
            changed = true;
        }
        if unit_logic_firing(world, allied_id) {
            simulate_logic_fire(world, out, &snapshot, delta_ticks);
            changed = true;
            continue;
        }
        if simulate_allied_oxynoe_repair(world, out, &snapshot, delta_ticks) {
            changed = true;
            continue;
        }
        let mut target = None;
        if !matches!(command, 1..=4) {
            if let Some((pos, x, y)) = ordered_opposing_building(world, &snapshot) {
                target = Some(aim::Target::building(world, pos, x, y));
            } else {
                let ordered = world
                    .unit_orders
                    .get(&allied_id)
                    .filter(|order| order.target_kind == 2)
                    .map(|order| order.target_id);
                target = ordered
                    .and_then(|id| {
                        world
                            .enemies
                            .get(&id)
                            .filter(|u| u.team != snapshot.team && u.health > 0.0)
                            .map(|u| aim::Target::unit(&u))
                    })
                    .or_else(|| aim::acquire(world, &snapshot));
            }
        }
        let orders = aim::Orders {
            target,
            shoot: !boosting,
            hold: hold_fire,
            logic: false,
        };
        changed |= aim::drive(world, out, &snapshot, orders, delta_ticks).changed;
    }
    changed
}

/// Tick-driven weapons for units possessed through `UnitControl`.
///
/// Client snapshots only carry aim/trigger state; cadence, mount timers,
/// damage and projectile ownership stay server-authoritative. The regular AI
/// loop excludes these ids, so this is the single firing owner while a player
/// possesses a unit.
pub fn simulate_controlled_unit_weapons(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) -> bool {
    let mut controllers: Vec<_> = world
        .player_sessions
        .iter()
        .filter(|session| session.controlled_unit.building_position().is_none())
        .map(|session| session.clone())
        .collect();
    controllers.sort_by_key(|s| s.unit_id);
    let mut changed = false;
    for controller in controllers {
        let Some(unit_id) = controller.controlled_unit.standard_id() else {
            changed |= crate::network::combat::avatar::update(world, out, &controller, delta_ticks);
            continue;
        };
        let Some(snapshot) = world.enemies.get(&unit_id).map(|unit| unit.clone()) else {
            continue;
        };
        if snapshot.health <= 0.0 || player_team(world, &controller) != snapshot.team {
            continue;
        }
        let valid = controller.mouse_x.is_finite() && controller.mouse_y.is_finite();
        let shoot = controller.shooting
            && valid
            && controller.last_shot.elapsed() <= std::time::Duration::from_millis(500);
        let pointer = if valid {
            (controller.mouse_x, controller.mouse_y)
        } else {
            (snapshot.x, snapshot.y)
        };
        let aim = crate::network::combat::aim::pointer(&snapshot, pointer);
        world.weapon_aims.insert((false, unit_id), aim);
        changed |= mounts::update(
            world,
            out,
            &snapshot,
            crate::state::weapons::Command {
                aim,
                shoot,
                rotate: shoot,
            },
            delta_ticks,
        );
    }
    changed
}

pub fn simulate_unit_elevation(world: &DynamicWorld, delta_ticks: f32) -> bool {
    use crate::network::units::terrain::{solid_under, Landings};
    let ids = world.active_unit_ids();
    let mut landings = None;
    let mut changed = false;
    for id in ids {
        let Some(snapshot) = world
            .enemies
            .get(&id)
            .filter(|u| boost_properties(u.unit_type).is_some())
            .map(|unit| unit.clone())
        else {
            continue;
        };
        let controlled_boosting = controlling_player_for_unit(world, id).and_then(|player_id| {
            world
                .player_sessions
                .iter()
                .find(|session| session.id == player_id)
                .map(|session| session.boosting)
        });
        // GroundAI controls descent itself. Its current elevation is held
        // over a solid tile and it does not request a new boost there.
        if controlled_boosting.is_none()
            && matches!(snapshot.authority, UnitAuthority::DefaultAi)
            && !unit_uses_command_ai(Some(world), &snapshot)
        {
            continue;
        }
        let builder_boost = world
            .game_state
            .extras
            .builders
            .get(&id)
            .filter(|s| {
                use crate::state::game_state::BuilderMode;
                let command = world
                    .unit_orders
                    .get(&id)
                    .map_or_else(|| default_unit_command(snapshot.unit_type), |o| o.command);
                matches!(
                    (command, s.mode),
                    (2, BuilderMode::Rebuild)
                        | (3, BuilderMode::Assist)
                        | (2 | 3, BuilderMode::Prebuild)
                )
            })
            .map(|s| s.boosting);
        if builder_boost == Some(None) && controlled_boosting.is_none() {
            continue;
        }
        let wants_boost = controlled_boosting
            .or(builder_boost.flatten())
            .unwrap_or_else(|| {
                if matches!(snapshot.authority, UnitAuthority::Logic { .. }) {
                    return world
                        .game_state
                        .extras
                        .logic_controls
                        .get(&id)
                        .is_some_and(|c| c.boost);
                }
                let mining = world
                    .unit_orders
                    .get(&id)
                    .is_some_and(|order| order.command == 4)
                    && crate::game::unit_types::unit_stats(snapshot.unit_type)
                        .is_some_and(|stats| stats.boost_when_mining);
                mining
                    || world.unit_orders.get(&id).is_some_and(|o| o.command == 5)
                    || (unit_has_stance(world, id, 5)
                        && !boost_should_land_near_target(world, &snapshot))
            });
        let obstruction = !wants_boost
            && (solid_under(world, &snapshot)
                || snapshot.elevation >= 0.09
                    && landings
                        .get_or_insert_with(|| Landings::new(world))
                        .occupied(world, &snapshot));
        let target = f32::from(wants_boost || obstruction);
        let Some(mut unit) = world.enemies.get_mut(&id) else {
            continue;
        };
        let (_, rise, descent) = boost_properties(unit.unit_type).unwrap();
        let rate = if target > unit.elevation {
            rise
        } else {
            descent
        };
        let before = unit.elevation;
        if unit.elevation < target {
            unit.elevation = (unit.elevation + rate * delta_ticks.max(0.0)).min(target);
        } else {
            unit.elevation = (unit.elevation - rate * delta_ticks.max(0.0)).max(target);
        }
        changed |= (unit.elevation - before).abs() > f32::EPSILON;
    }
    changed
}

/// All builders contribute to a live construct before committing placement.
pub(crate) fn finish_ai_reconstruction(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    builder_id: i32,
    build: AiConstruction,
) -> bool {
    let AiConstruction {
        position,
        block,
        rotation,
        team,
        config,
        occupied,
    } = build;
    if !world.tiles.get(&position).is_some_and(|t| {
        crate::network::buildings::construction::is_construct_block(t.block)
            && t.team == team
            && t.stored_amount == i32::from(block)
    }) {
        return false;
    }
    if let Some(template) = world
        .base_building_templates
        .iter()
        .find(|template| {
            template.position == position && template.block == block && template.team == team
        })
        // Powered rebuilds must stay in the dynamic authoritative registry:
        // placement lifecycle and the server PowerGraph both consume it.
        .filter(|_| power_role(block).is_none())
    {
        world.tiles.remove(&position);
        world.base_buildings.insert(
            position,
            BaseBuildingState {
                health: crate::game::content::block_health(block),
                inventory: Vec::new(),
                ..template.clone()
            },
        );
    } else {
        let generation = crate::network::world::assign_new_building_generation(world, position);
        world.tiles.insert(
            position,
            DynamicTile {
                logic_control: None,
                payload_inventory: Vec::new(),
                position,
                block,
                rotation,
                team,
                config: config.clone(),
                enabled: true,
                message: None,
                occupied,
                stored_item: -1,
                stored_amount: 0,
                production_progress: 0.0,
                transport_progress: 0.0,
                ammo_units: 0.0,
                inventory: Vec::new(),
                power_stored: 0.0,
                power_links: Vec::new(),
                liquid_inventory: Vec::new(),
                stored_liquid: -1,
                liquid_amount: 0.0,
                output_liquid_amount: 0.0,
                junction_items: Vec::new(),
                mass_driver_incoming: Vec::new(),
                mass_driver_rotation: 90.0,
                mass_driver_waiting: Vec::new(),
                payload: None,
                payload_progress: 0.0,
                payload_rotation: 0.0,
                payload_accum: Vec::new(),
                health: crate::game::content::block_health(block),
                door_open: false,
                shield: crate::game::content::block_stats(block).shield_health,
                light_color: crate::network::world::default_light_color(),
                modifiers: Default::default(),
                building_data: None,
                memory: crate::network::economy::memory_capacity(block)
                    .map(|capacity| vec![0.0; capacity])
                    .unwrap_or_default(),
                duct_rec_dir: 0,
                unloader_offset: 0,
                conveyor_items: Vec::new(),
                turret: None,
                factory_command: None,
                stack_state: 0,
                stack_link: -1,
                stack_cooldown: 0.0,
                generation,
            },
        );
    }
    crate::network::buildings::construction::remove_team_plan(
        world,
        team,
        (position >> 16) as i16,
        position as i16,
    );
    let placement_changes = building_placement::after_placement(world, position, &config);
    let final_config = world
        .tiles
        .get(&position)
        .map(|tile| tile.config.clone())
        .unwrap_or(config);
    invalidate_navigation_for_block(world, block);
    if let Ok(payload) =
        encode_construct_finish_for_unit(builder_id, position, block, rotation, team, &final_config)
    {
        if let Ok(frame) = frame_generated_packet(CONSTRUCT_FINISH_PACKET_ID, &payload, false) {
            out.broadcast(frame);
        }
    }
    let actor_id = world
        .player_sessions
        .iter()
        .next()
        .map(|session| session.id)
        .unwrap_or(1);
    let _ = broadcast_placement_power_configs(out, actor_id, &placement_changes);
    true
}

pub fn simulate_support_units(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) -> bool {
    let ids: Vec<_> = world
        .enemies
        .iter()
        .filter(|unit| {
            crate::game::unit_types::unit_type_allows_command(unit.unit_type, 4)
                && !unit_is_player_controlled(world, unit.id)
                && !matches!(
                    unit.authority,
                    UnitAuthority::Player { .. } | UnitAuthority::Logic { .. }
                )
        })
        .map(|unit| unit.id)
        .collect();
    let mut changed = false;
    for id in ids {
        let Some(snapshot) = world.enemies.get(&id).map(|unit| unit.clone()) else {
            continue;
        };
        let command = world
            .unit_orders
            .get(&id)
            .map(|order| order.command)
            .unwrap_or_else(|| default_unit_command(snapshot.unit_type));
        if command == 4 {
            changed |= simulate_mono_mining(world, out, id, delta_ticks);
        }
    }
    changed
}

mod miner;
pub use miner::simulate_mono_mining;
#[cfg(test)]
pub(crate) use miner::{miner_target_item, mono_target_item};
