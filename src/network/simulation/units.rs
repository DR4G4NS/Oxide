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
    boost_properties, collision_position_passable, damaged_allied_building_target,
    effective_unit_build_speed, effective_unit_damage_multiplier, effective_unit_reload_delta,
    invalidate_navigation_for_block, unit_can_shoot, unit_collision_layer,
};
use crate::network::combat::*;
use crate::network::economy::has_requirements;
use crate::network::economy::*;
use crate::network::protocol::*;
use crate::network::simulation::{
    simulate_enemy_statuses, simulate_logic_fire, simulate_logic_mining,
};
use crate::network::units::controller::unit_is_player_controlled;
use crate::network::units::mining::{heal_building_for_team, nearest_mineable_ore};
use crate::network::units::unit_orders::{
    advance_unit_order, apply_ordered_unit_movement, builder_unit_hit_size,
    ordered_opposing_building, unit_build_range, unit_has_stance, unit_logic_firing, unit_mining,
};
use crate::network::units::*;
use crate::network::wire::auth::player_team;
use crate::network::wire::client_snapshot::raw_mine_result;
use crate::network::wire::encode::{encode_build_destroyed_frame, frame_generated_packet};
use crate::network::wire::persistence::encode_construct_finish_for_unit;
use crate::network::wire::tile_config::broadcast_placement_power_configs;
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

/// Explicit repair request retained for callers of the library API.
/// Vanilla CommandAI only acquires enemies on this hull. Its plasma
/// can still heal an ally between the shooter and the selected target.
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
    let mut changed = false;
    let mut landings = terrain::LandingPass::default();
    let landed = crate::network::combat::update_unit_group(world, out, delta_ticks, |allied_id| {
        if let Some(snapshot) = world.enemies.get(&allied_id).map(|u| u.clone()) {
            let slot = if unit_is_player_controlled(world, allied_id) {
                Slot::Pilot
            } else {
                Slot::Isolated
            };
            changed |= allied_turn(world, out, delta_ticks, snapshot, slot, &mut landings, None);
        }
    });
    changed || landed
}

#[derive(PartialEq, Eq)]
pub(super) enum Slot {
    Pilot,
    Isolated,
    Live,
}

pub(super) fn allied_turn(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
    mut snapshot: EnemyUnit,
    slot: Slot,
    landings: &mut terrain::LandingPass,
    lanes: Option<&mut aim::command::wave::Lanes>,
) -> bool {
    let mut changed = false;
    let allied_id = snapshot.id;
    if snapshot.health > 0.
        && !snapshot.payloads.is_empty()
        && crate::network::economy::payload::flight::apply(world, out, &snapshot, delta_ticks)
    {
        changed = true;
        let Some(body) = world.enemies.get(&allied_id) else {
            return changed;
        };
        snapshot.payloads.clone_from(&body.payloads);
    }
    if snapshot.entity_class == 39 || snapshot.health <= 0. || slot == Slot::Pilot {
        return changed;
    }
    let logic = unit_bound_to_logic(world, allied_id);
    if !logic && !unit_uses_command_ai(Some(world), &snapshot) {
        return changed;
    }
    if logic {
        let ramming = unit_has_stance(world, allied_id, 4);
        let now = *world.game_state.simulation_time.read();
        let turn = crate::network::units::logic_turn(
            world,
            out,
            &snapshot,
            delta_ticks,
            Some(now),
            landings,
            slot == Slot::Live,
        );
        changed |= turn != LogicTurn::Skipped && !ramming;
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
        if unit_mining(world, allied_id) && !builder::actively_building(world, &snapshot) {
            simulate_logic_mining(world, &snapshot, delta_ticks);
            changed = true;
        }
        // Even an idle trigger must cool down and release the previous order.
        super::logic::finish_aim(world, out, &snapshot, delta_ticks, turn);
        changed |= unit_logic_firing(world, allied_id);
        if turn == LogicTurn::LastAim {
            release_logic_control(world, allied_id);
            changed = true;
        }
        return changed;
    }
    use crate::network::units::unit_orders;
    let mut order = unit_orders::current_order(world, &snapshot);
    let controller = order.command;
    if !matches!(controller, 2 | 3) {
        changed |= builder::passive_work(world, out, &mut snapshot, delta_ticks);
    }
    aim::command::support::work_command(world, &snapshot, controller);
    if controller == 4 && crate::game::unit_types::unit_type_allows_command(snapshot.unit_type, 4) {
        changed |= miner::update(world, out, snapshot, delta_ticks, landings);
        return changed;
    }
    if matches!(controller, 2 | 3) && effective_unit_build_speed(&snapshot).is_some() {
        if crate::network::units::controller::builder_uses_wave_ai(world, snapshot.team) {
            builder::passive_work(world, out, &mut snapshot, delta_ticks);
            aim::command::wave::command_worker(
                world,
                out,
                lanes,
                &mut snapshot,
                delta_ticks,
                false,
            );
            return true;
        }
        changed |= builder::update(world, out, &snapshot, controller, delta_ticks);
        return changed;
    }
    // Steering, target selection and mounting share a single view
    // of the unit before aiming. Integrate each chassis only once.
    if unit_orders::drives_chassis(&order) {
        return changed
            | unit_orders::drive_current(world, out, snapshot, order, delta_ticks, landings);
    }
    unit_orders::prune_invalid_queued_targets(world, &mut order);
    let command = order.command;
    let hold_fire = order.stances & (1 << 1) != 0;
    let boosting = order.stances & (1 << 5) != 0 && snapshot.elevation > 0.;
    if unit_mining(world, allied_id) && !matches!(command, 0 | 5) {
        simulate_logic_mining(world, &snapshot, delta_ticks);
        changed = true;
    }
    if unit_logic_firing(world, allied_id) {
        simulate_logic_fire(world, out, &snapshot, delta_ticks);
        changed = true;
        return changed;
    }
    let mut target = None;
    if !matches!(command, 1..=4) {
        let building = (order.target_kind == 1)
            .then(|| ordered_opposing_building(world, &snapshot, order.target_id))
            .flatten();
        if let Some((pos, x, y)) = building {
            target = Some(aim::Target::building(world, pos, x, y));
        } else {
            let ordered = (order.target_kind == 2).then_some(order.target_id);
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
        logic: None,
        boost: false,
    };
    changed |= aim::drive(world, out, &snapshot, orders, delta_ticks).changed;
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
        changed |= controlled_turn(world, out, delta_ticks, controller);
    }
    changed
}

pub(super) fn controlled_turn(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
    mut controller: SessionPlayer,
) -> bool {
    let mut changed = false;
    changed |= crate::network::units::bound_controlled(world, &mut controller, delta_ticks);
    let Some(unit_id) = controller.controlled_unit.standard_id() else {
        changed |= crate::network::combat::avatar::update(world, out, &controller, delta_ticks);
        return changed;
    };
    let Some(mut snapshot) = world.enemies.get(&unit_id).map(|unit| unit.clone()) else {
        return changed;
    };
    if snapshot.health <= 0.0 || player_team(world, &controller) != snapshot.team {
        return changed;
    }
    crate::network::combat::abilities::after_motion(world, out, &mut snapshot);
    let valid = controller.mouse_x.is_finite() && controller.mouse_y.is_finite();
    // ClientSnapshot latches the trigger until the next control sample
    // or a change of owner. A paused simulation has no wall-clock lease.
    let shoot = controller.shooting && valid;
    let pointer = if valid {
        (controller.mouse_x, controller.mouse_y)
    } else {
        (snapshot.x, snapshot.y)
    };
    let aim = controller
        .weapon_aim
        .unwrap_or_else(|| crate::network::combat::aim::pointer(&snapshot, pointer));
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
    changed
}

fn liftable(world: &DynamicWorld, id: i32) -> Option<EnemyUnit> {
    world
        .enemies
        .get(&id)
        .filter(|u| {
            !matches!(u.authority, UnitAuthority::Logic { .. })
                && boost_properties(u.unit_type).is_some()
        })
        .map(|unit| unit.clone())
}

fn apply_elevation(
    world: &DynamicWorld,
    snapshot: &EnemyUnit,
    boost: bool,
    dt: f32,
    landings: &mut terrain::LandingPass,
) -> bool {
    let elevation = landings.next_elevation(world, snapshot, boost, dt);
    let Some(mut unit) = world.enemies.get_mut(&snapshot.id) else {
        return false;
    };
    let before = unit.elevation;
    unit.elevation = elevation;
    (elevation - before).abs() > f32::EPSILON
}

/// Player updates precede the unit pass. Each new landing must already
/// be visible when the next pilot checks whether the ground is clear.
pub(crate) fn pilot_elevation(world: &DynamicWorld, delta_ticks: f32) -> bool {
    let mut requests: Vec<_> = world
        .player_sessions
        .iter()
        .filter_map(|p| Some((p.id, p.controlled_unit.standard_id()?, p.boosting)))
        .collect();
    super::teams::assignment::sort_players(world, &mut requests, |p| p.0);
    let mut landings = terrain::LandingPass::default();
    let mut changed = false;
    for (_, id, boost) in requests {
        if let Some(unit) = liftable(world, id) {
            changed |= apply_elevation(world, &unit, boost, delta_ticks, &mut landings);
        }
    }
    changed
}

/// Isolated step for callers that have not driven the unit controllers.
pub fn simulate_unit_elevation(world: &DynamicWorld, delta_ticks: f32) -> bool {
    let mut changed = pilot_elevation(world, delta_ticks);
    let mut landings = terrain::LandingPass::default();
    for id in world.updating_unit_ids() {
        let Some(snapshot) = liftable(world, id) else {
            continue;
        };
        if unit_is_player_controlled(world, id) {
            continue;
        }
        // GroundAI controls descent itself. Its current elevation is held
        // over a solid tile and it does not request a new boost there.
        if matches!(snapshot.authority, UnitAuthority::DefaultAi)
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
        if builder_boost == Some(None) {
            continue;
        }
        let wants_boost = builder_boost.flatten().unwrap_or_else(|| {
            let mining = world
                .unit_orders
                .get(&id)
                .is_some_and(|order| order.command == 4)
                && crate::game::unit_types::unit_stats(snapshot.unit_type)
                    .is_some_and(|stats| stats.boost_when_mining);
            let main = world
                .game_state
                .extras
                .weapons
                .get(&id)
                .and_then(|w| w.tracking.main);
            mining || aim::command::wants_boost(world, &snapshot, main)
        });
        changed |= apply_elevation(world, &snapshot, wants_boost, delta_ticks, &mut landings);
    }
    changed
}

/// All builders contribute to a live construct before committing placement.
pub(crate) fn finish_ai_reconstruction(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    builder_id: impl Into<crate::network::world::BuilderRef>,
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
    let builder_id =
        crate::network::buildings::construction::work::credited(world, position, builder_id.into());
    // A map template describes the building that died. Every completed
    // site has new modules, a new identity and its own local inventory.
    // Base-only registry entries remain a compatibility path for old saves.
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
    crate::network::buildings::construction::cores::register(world, team, position, block);
    crate::network::buildings::plans::placed(world, team, position, block);
    let placement_changes = building_placement::after_placement(world, position, &config);
    let final_config = world
        .tiles
        .get(&position)
        .map(|tile| tile.config.clone())
        .unwrap_or(config);
    invalidate_navigation_for_block(world, block);
    crate::network::buildings::construction::placed_block(world, builder_id, team, position, block);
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

pub(crate) mod miner;
pub use miner::simulate_mono_mining;
#[cfg(test)]
pub(crate) use miner::{miner_target_item, mono_target_item};
