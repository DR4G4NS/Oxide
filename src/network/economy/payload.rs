//! Payload domain. The listener adapter re-exports these through
//! crate::network::listener::*.

pub(crate) mod flight;

/// Detached buildings use the global empty tile, 20 below Short.MAX_VALUE.
pub(crate) const EMPTY_TILE: i32 = (32747 << 16) | 32747;

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use crate::logic::*;
use crate::network::buildings::snapshot::{
    build_payload_version, encode_payload_build_sync, is_pickup_payload_supported,
};
use crate::network::buildings::{
    payload::processing_payload, payload_conveyor, placement as building_placement,
};
use crate::network::combat::unit_combat::unit_hit_size;
use crate::network::economy::*;
use crate::network::protocol::*;
use crate::network::units::*;
use crate::network::world::*;
use dashmap::DashMap;

use crate::network::buildings::construction::dynamic_at;
use crate::network::economy::spec::{
    accept_logistics_item_from, configured_link, inventory_remove, offset_position,
    storage_capacity,
};
use crate::network::wire::frame_generated_packet;

pub(crate) fn payload_capacity(unit_type: i16) -> f32 {
    crate::game::unit_types::unit_stats(unit_type).map_or(0.0, |stats| stats.payload_capacity)
}

pub(crate) fn payload_used(unit: &EnemyUnit) -> f32 {
    // Java starts at +0.0. Sum<f32> uses -0.0 for an empty iterator,
    // which the processor exposes through the sensor's numeric value.
    unit.payloads
        .iter()
        .fold(0., |area, p| area + payload_used_of(p))
}

/// TypeIO's two internal block-unit kinds have zero size. They keep their
/// actual size as cargo, independently of the collision fallback.
pub(crate) fn unit_cargo_area(kind: i16) -> f32 {
    crate::game::content::unit_movement(kind).hit_size.powi(2)
}

pub(crate) fn payload_fits_limit(payload: &CarriedPayload, limit: f32) -> bool {
    match payload {
        CarriedPayload::Unit(unit) => {
            crate::game::content::unit_movement(unit.unit_type).hit_size / 8.0 <= limit + 0.001
        }
        CarriedPayload::Build(build) => {
            f32::from(crate::game::content::block_size(build.tile.block)) <= limit + 0.001
        }
    }
}

/// Official `UnitPayload.dump` world predicate (ASTRA F05): cap/ban are
/// checked by the caller; this covers solidity, terrain and occupancy.
pub(crate) fn payload_dump_world_clear(
    world: &DynamicWorld,
    unit: &EnemyUnit,
    x: f32,
    y: f32,
) -> bool {
    // UnitPayload tests one world unit ahead so a payload at a building
    // edge is tested against the output tile, for all four orientations.
    let angle = unit.rotation.to_radians();
    if !crate::network::combat::collision_position_passable(
        world,
        unit,
        x + angle.cos(),
        y + angle.sin(),
    ) {
        return false;
    }
    let movement = crate::game::content::unit_movement(unit.unit_type);
    movement.flying
        || !world.enemies.iter().any(|other| {
            let other_movement = crate::game::content::unit_movement(other.unit_type);
            unit_is_grounded(other.elevation)
                && other_movement.allow_leg_step == movement.allow_leg_step
                && intersects_unit_box(
                    x,
                    y,
                    movement.hit_size * 0.7 * 1.05,
                    &other,
                    other_movement.hit_size,
                )
        })
}

/// Units.count intersects each unit's square hitbox with the query rectangle.
fn intersects_unit_box(x: f32, y: f32, query_size: f32, unit: &EnemyUnit, other_size: f32) -> bool {
    let half = (query_size + other_size) * 0.5;
    (unit.x - x).abs() < half && (unit.y - y).abs() < half
}

/// An emerging payload adds velocity to grounded neighbours. A radius
/// overlap implies the square overlap used by the original spatial query.
pub(crate) fn push_output(
    world: &DynamicWorld,
    cargo: &CarriedPayload,
    position: (f32, f32),
    progress: f32,
) {
    const START: f32 = 0.55;
    if progress <= START {
        return;
    }
    use crate::game::content::{block_size, unit_movement};
    let (radius, layer) = match cargo {
        CarriedPayload::Unit(u) => (
            unit_hit_size(u.unit_type) * 0.5,
            unit_movement(u.unit_type).allow_leg_step,
        ),
        CarriedPayload::Build(b) => (f32::from(block_size(b.tile.block)) * 4., false),
    };
    let force = (((progress - START) / (1. - START)) * 1.1).min(1.);
    for mut u in world.enemies.iter_mut() {
        if !unit_is_grounded(u.elevation) || unit_movement(u.unit_type).allow_leg_step != layer {
            continue;
        }
        let dx = u.x - position.0;
        let dy = u.y - position.1;
        let r = radius + unit_hit_size(u.unit_type) * 0.5;
        let distance2 = dx * dx + dy * dy;
        let overlap = r - distance2.sqrt();
        if overlap > 0. && distance2 > 0. {
            let step = overlap.min(1.);
            let scale = (step * step / distance2).sqrt();
            u.velocity_x += dx * scale * force;
            u.velocity_y += dy * scale * force;
        }
    }
}

pub(crate) fn launch_unit_payload(world: &DynamicWorld, unit: &mut EnemyUnit) {
    {
        let mut state = world.game_state.extras.destruction.lock();
        unit.velocity_x += state.rand.range(0.5);
        unit.velocity_y += state.rand.range(0.5);
    }
    unit.unpack_activity(world);
    crate::network::units::initial_legs(world, unit, true);
}

pub(crate) fn payload_block_limit(block: i16) -> Option<f32> {
    crate::game::building::payload(block)
        .filter(|_| !matches!(block, 406 | 407 | 416))
        .map(|s| {
            if block == 417 {
                f32::INFINITY
            } else {
                s.payload_limit
            }
        })
}

/// Serpulo unit factories (377-379), reconstructors (380-383), Erekir
/// fabricators (386-388) and refabricators (389-392). These are the
/// `UnitBlock` descendants that hold a `UnitPayload` and slide it with
/// `payVector` (see ARCHITECTURE legacy-field table).
pub(crate) fn is_unit_payload_block(block: i16) -> bool {
    matches!(block, 377..=383 | 386..=392)
}

/// The sender center determines building cargo. Units carry their own position.
pub(crate) fn entry_limit(tile: &DynamicTile) -> f32 {
    let size = f32::from(crate::game::content::block_size(tile.block)) * 8.;
    match tile.payload.as_deref() {
        Some(CarriedPayload::Unit(unit)) => size * 0.7 + unit_hit_size(unit.unit_type) * 0.5,
        _ => size * 0.5,
    }
}

pub(crate) fn unit_block_pay_vector(tile: &DynamicTile) -> (f32, f32) {
    if let Some(crate::network::buildings::data::BuildingData::Payload(p)) =
        tile.building_data.as_deref()
    {
        return (p.x, p.y);
    }
    match tile.payload_accum.as_slice() {
        [x, y] => (*x, *y),
        _ => (0.0, 0.0),
    }
}

/// Official `payRotation`. `updatePayload` lerps this toward `rotdeg()` when
/// empty; a held unit keeps the live heading (including 0). Unset empty
/// tiles therefore write the block facing, matching a settled factory.
pub(crate) fn unit_block_pay_rotation(tile: &DynamicTile) -> f32 {
    if tile.payload.is_some() || tile.payload_rotation != 0.0 {
        tile.payload_rotation
    } else {
        f32::from(tile.rotation) * 90.0
    }
}

pub(crate) fn payload_block_accepts(block: i16, payload: &CarriedPayload) -> bool {
    match block {
        // UnitFactoryBuild.acceptPayload is always false (ASTRA F04).
        377..=379 | 386..=388 => false,
        380..=383 | 389..=392 => match payload {
            CarriedPayload::Unit(unit) => reconstructor_upgrade(block, unit.unit_type).is_some(),
            CarriedPayload::Build(_) => false,
        },
        393..=395 => (0..=1).any(|tier| {
            assembler_plan(block, tier).is_some_and(|(_, _, requirements)| match payload {
                CarriedPayload::Unit(unit) => requirements[0].0 == unit.unit_type,
                CarriedPayload::Build(build) => requirements[1].0 == build.tile.block,
            })
        }),
        404 | 405 => match payload {
            CarriedPayload::Unit(unit) => {
                crate::game::content::unit_requirements(unit.unit_type).is_some()
            }
            CarriedPayload::Build(build) => {
                !crate::game::content::block_requirements(build.tile.block).is_empty()
            }
        },
        408 | 409 => crate::network::buildings::payload_loader::accepts(block, payload),
        _ => payload_block_limit(block).is_some_and(|limit| payload_fits_limit(payload, limit)),
    }
}

pub(crate) fn insert_into_payload_conveyor(
    world: &DynamicWorld,
    carrier: &EnemyUnit,
    payload: &CarriedPayload,
) -> bool {
    let position = (crate::network::combat::world_to_tile(carrier.x) << 16)
        | (crate::network::combat::world_to_tile(carrier.y) & 0xffff);
    let Some(tile) = dynamic_at(world, position) else {
        return false;
    };
    let Some(limit) = payload_block_limit(tile.block) else {
        return false;
    };
    if tile.team != carrier.team
        || (!tile.enabled && !matches!(tile.block, 380..=383 | 389..=396))
        || tile.payload.is_some()
        || !payload_fits_limit(payload, limit)
        || !payload_block_accepts(tile.block, payload)
        || (matches!(tile.block, 380..=383 | 389..=396)
            && !front_accepts_payload(world, &tile, &tile, payload))
    {
        return false;
    }
    let Some(mut live) = world.tiles.get_mut(&tile.position) else {
        return false;
    };
    live.payload = Some(Box::new(payload.clone()));
    if matches!(live.block, 398..=401) {
        let now = *world.game_state.simulation_time.read();
        payload_conveyor::receive(&mut live, None, now);
        drop(live);
        payload_conveyor::pick(world, &crate::network::outbound::NOOP, &tile, 0.);
    } else {
        live.payload_progress = 0.;
        live.payload_rotation = carrier.rotation;
        initialize_received_unit_payload(&mut live, carrier.x, carrier.y, carrier.rotation);
    }
    true
}

pub(crate) fn offset_position_by(position: i32, rotation: u8, amount: i32) -> i32 {
    let x = (position >> 16) as i16 as i32;
    let y = position as i16 as i32;
    let (dx, dy) = match rotation % 4 {
        0 => (amount, 0),
        1 => (0, amount),
        2 => (-amount, 0),
        _ => (0, -amount),
    };
    ((x + dx) << 16) | ((y + dy) & 0xffff)
}

pub(crate) fn valid_payload_mass_driver_link(
    world: &DynamicWorld,
    driver: &DynamicTile,
) -> Option<i32> {
    let target = configured_link(driver, world.width, world.height)?;
    let other = dynamic_at(world, target)?;
    let range = crate::game::building::driver(driver.block)?.range;
    (other.position != driver.position
        && other.block == driver.block
        && other.team == driver.team
        && crate::network::buildings::driver::distance(driver.position, other.position) <= range)
        .then_some(other.position)
}

pub(crate) fn refresh_build_payload_sync(
    world: &DynamicWorld,
    power: &std::collections::HashMap<i32, f32>,
    payload: &mut CarriedBuildPayload,
) -> bool {
    let mut sync = Vec::new();
    if encode_payload_build_sync(&mut sync, &payload.tile, power, world).is_err() {
        return false;
    }
    payload.version = build_payload_version(payload.tile.block);
    payload.sync = sync;
    true
}

pub(crate) fn transfer_payload_forward(world: &DynamicWorld, source: &DynamicTile) -> bool {
    let dist = i32::from(crate::game::content::block_size(source.block)) / 2 + 1;
    let target_position = offset_position_by(source.position, source.rotation, dist);
    let Some(target) = dynamic_at(world, target_position) else {
        return false;
    };
    let now = *world.game_state.simulation_time.read();
    if !payload_conveyor::transfer(world, source, &target, now) {
        return false;
    }
    payload_conveyor::pick(world, &crate::network::outbound::NOOP, &target, 0.);
    if let Some(mut t) = world
        .tiles
        .get_mut(&source.position)
        .filter(|b| b.identity() == source.identity())
    {
        if crate::network::economy::reconstructor_recipe(t.block).is_none() {
            t.production_progress = 0.;
        }
    }
    true
}

pub(crate) fn carried_payload_requirements(
    payload: &CarriedPayload,
) -> Option<(f32, Vec<(i16, i32)>)> {
    match payload {
        CarriedPayload::Unit(unit) => crate::game::content::unit_requirements(unit.unit_type)
            .map(|(time, requirements)| (time, requirements.to_vec())),
        CarriedPayload::Build(build) => {
            let requirements = crate::game::content::block_requirements(build.tile.block);
            (!requirements.is_empty()).then(|| {
                (
                    crate::game::content::block_build_time(build.tile.block),
                    requirements
                        .iter()
                        .filter_map(|(item, amount)| {
                            i16::try_from(*item).ok().map(|item| (item, *amount))
                        })
                        .collect(),
                )
            })
        }
    }
}

pub(crate) fn decode_constructor_recipe(block: i16, config: &[u8]) -> Option<i16> {
    let recipe = match config {
        [5, 1, high, low] => i16::from_be_bytes([*high, *low]),
        _ => return None,
    };
    crate::game::building::construction(block, recipe).map(|record| record.block)
}

pub(crate) fn constructor_item_capacity(block: i16, config: &[u8], item: i16) -> i32 {
    decode_constructor_recipe(block, config)
        .and_then(|recipe| {
            crate::game::content::block_requirements(recipe)
                .iter()
                .find(|(accepted, _)| i16::try_from(*accepted).ok() == Some(item))
                .map(|(_, amount)| amount.saturating_mul(2))
        })
        .unwrap_or(0)
}

pub(crate) fn encode_picked_unit_payload_frame(
    carrier_id: i32,
    target_id: i32,
) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::Writes;

    let mut payload = Vec::with_capacity(10);
    payload.write_b(2)?;
    payload.write_i(carrier_id)?;
    payload.write_b(2)?;
    payload.write_i(target_id)?;
    frame_generated_packet(PICKED_UNIT_PAYLOAD_PACKET_ID, &payload, false)
}

pub(crate) fn encode_picked_build_payload_frame(
    carrier_id: i32,
    position: i32,
    on_ground: bool,
) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::Writes;

    let mut payload = Vec::with_capacity(10);
    payload.write_b(2)?;
    payload.write_i(carrier_id)?;
    payload.write_i(position)?;
    payload.write_bool(on_ground)?;
    frame_generated_packet(PICKED_BUILD_PAYLOAD_PACKET_ID, &payload, false)
}

pub(crate) fn drop_carried_build(
    world: &DynamicWorld,
    carrier: &EnemyUnit,
    payload: CarriedBuildPayload,
) -> Option<building_placement::PlacementChanges> {
    drop_carried_build_at(world, carrier.x, carrier.y, payload)
}

pub(crate) fn drop_carried_build_at(
    world: &DynamicWorld,
    x: f32,
    y: f32,
    payload: CarriedBuildPayload,
) -> Option<building_placement::PlacementChanges> {
    let size = crate::game::content::block_size(payload.tile.block);
    let offset = if size.is_multiple_of(2) { 4.0 } else { 0.0 };
    let tile_x = crate::network::combat::world_to_tile(x - offset);
    let tile_y = crate::network::combat::world_to_tile(y - offset);
    let position = (tile_x << 16) | (tile_y & 0xffff);
    let (team, block) = (payload.tile.team, payload.tile.block);
    use crate::network::buildings::construction::{
        block_footprint, live_team_building_count, placement_blocked_by_cores, sites, work,
    };
    let cells = block_footprint(world, position, block)?;
    if world.wave_rules.read().block_limits.contains_key(&block) {
        let count = live_team_building_count(world, team, block);
        if world
            .wave_rules
            .read()
            .is_over_placement_limit(block, count, team)
        {
            return None;
        }
    }
    if (team != 0 && placement_blocked_by_cores(world, position, block, team))
        || work::occupied_by_ground_unit(world, position, block)
        || !sites::terrain(world, team, block, position, payload.tile.rotation, &cells)
        || cells.iter().any(|&key| {
            !crate::game::content::block_placement(
                crate::network::buildings::construction::effective_block(world, key),
            )
            .always_replace
        })
    {
        return None;
    }
    let changes = building_placement::attach_building_to_world(world, payload.tile, position)?;
    crate::network::buildings::plans::placed(world, team, position, block);
    Some(changes)
}

pub(crate) fn payload_carrier(world: &DynamicWorld, player: &SessionPlayer) -> Option<EnemyUnit> {
    match player.controlled_unit {
        ControlledUnit::Core => crate::network::combat::avatar::body(world, player.unit_id).filter(
            |u| matches!(u.authority,UnitAuthority::Player {player_id} if player_id==player.id),
        ),
        ControlledUnit::Standard(id) => world.enemies.get(&id).map(|unit| unit.clone()),
        ControlledUnit::Building(_) => None,
    }
}

/// Revalidate ownership and remaining capacity at the point the cargo changes.
/// All map guards are released before changing a tile or publishing a profile.
pub(crate) fn edit_hold(
    world: &DynamicWorld,
    carrier: &EnemyUnit,
    change: impl FnOnce(&mut Vec<CarriedPayload>) -> bool,
) -> bool {
    let id = carrier.id;
    let pilot = match carrier.authority {
        UnitAuthority::Player { player_id } if carrier.health > 0. => Some(player_id),
        _ => None,
    };
    let updated = if let Some(mut live) = world.enemies.get_mut(&id) {
        live.team == carrier.team
            && live.unit_type == carrier.unit_type
            && live.health > 0.
            && change(&mut live.payloads)
    } else if let Some(player_id) = pilot {
        if !world
            .player_sessions
            .get(&id)
            .is_some_and(|s| s.id == player_id && s.controlled_unit == ControlledUnit::Core)
        {
            return false;
        }
        let Some(mut player) = world.players.get_mut(&id).filter(|p| {
            p.player_id == player_id && p.team == carrier.team && !p.dead && p.health > 0.
        }) else {
            return false;
        };
        if !change(&mut player.payloads) {
            return false;
        }
        let profile = player.clone();
        drop(player);
        world.player_profiles.insert(profile.uuid.clone(), profile);
        true
    } else {
        // Revalidate and edit only the hold under the destruction lock.
        // Placement, calls and inventory lookups must stay outside it.
        let mut state = world.game_state.extras.destruction.lock();
        let Some(fall) = state.wrecks.iter_mut().find(|w| {
            w.unit.id == id && w.unit.team == carrier.team && w.unit.unit_type == carrier.unit_type
        }) else {
            return false;
        };
        if !change(&mut fall.unit.payloads) {
            return false;
        }
        if let Some(stats) = crate::game::unit_types::unit_stats(fall.unit.unit_type) {
            fall.hittable = stats.hittable
                || (stats.vulnerable_with_payloads && !fall.unit.payloads.is_empty());
        }
        true
    };
    if updated {
        world.persistence_dirty.store(true, Ordering::Relaxed);
    }
    updated
}

fn cargo_fits(kind: i16, hold: &[CarriedPayload], payload: &CarriedPayload) -> bool {
    hold.len() < crate::engine::save_io::MAX_CARRIED_PAYLOADS
        && (!matches!(payload, CarriedPayload::Unit(_)) || accepts_passenger(kind))
        && hold.iter().map(payload_used_of).sum::<f32>() + payload_used_of(payload)
            <= payload_capacity(kind) + 0.001
}

/// Return ownership to the caller when a pickup must be rolled back.
fn try_load(
    world: &DynamicWorld,
    carrier: &EnemyUnit,
    payload: Box<CarriedPayload>,
) -> Option<Box<CarriedPayload>> {
    let mut rejected = Some(payload);
    edit_hold(world, carrier, |hold| {
        if !cargo_fits(carrier.unit_type, hold, rejected.as_deref().unwrap()) {
            return false;
        }
        hold.push(*rejected.take().unwrap());
        true
    });
    rejected
}

pub(crate) fn building_center(position: i32, block: i16) -> (f32, f32) {
    let size = f32::from(crate::game::content::block_size(block));
    let offset = if size % 2.0 == 0.0 { 4.0 } else { 0.0 };
    (
        (position >> 16) as i16 as f32 * 8.0 + offset,
        (position as i16 as f32) * 8.0 + offset,
    )
}

pub(crate) fn building_can_pickup(
    world: &DynamicWorld,
    tile: &DynamicTile,
    carrier: &EnemyUnit,
) -> bool {
    let area = f32::from(crate::game::content::block_size(tile.block) * 8).powi(2);
    carrier.team == tile.team
        && payload_used(carrier) + area <= payload_capacity(carrier.unit_type) + 0.001
        && crate::game::content::block_placement(tile.block).can_pick_up
        && is_pickup_payload_supported(tile.block)
        && !super::storage_linked_to_core(world, tile)
}

pub(crate) fn player_is_dead(world: &DynamicWorld, player: &SessionPlayer) -> bool {
    world
        .players
        .get(&player.unit_id)
        .is_some_and(|state| state.dead)
        || world
            .player_profiles
            .get(&player.uuid)
            .is_some_and(|state| state.dead)
}

/// P0-10: `InputHandler.requestBuildPayload`. Returns frames to broadcast.
pub(crate) fn apply_request_build_payload(
    world: &DynamicWorld,
    player: &SessionPlayer,
    position: i32,
) -> Vec<Vec<u8>> {
    let Some(carrier) = payload_carrier(world, player) else {
        return Vec::new();
    };
    if payload_capacity(carrier.unit_type) <= 0.0 {
        return Vec::new();
    }
    let Some(tile) = dynamic_at(world, position) else {
        return Vec::new();
    };
    let (bx, by) = building_center(tile.position, tile.block);
    let size = f32::from(crate::game::content::block_size(tile.block));
    let range = 8.0 * size * 1.2 + 40.0;
    if (carrier.x - bx).hypot(carrier.y - by) > range {
        return Vec::new();
    }
    // `Teams.canInteract`: same team or derelict.
    if tile.team != 0 && tile.team != carrier.team {
        return Vec::new();
    }
    take_building(world, &carrier, &tile).into_iter().collect()
}

/// The player request and payTake differ in how they select a building.
/// Both first try the current load, then the building itself.
fn take_building(world: &DynamicWorld, carrier: &EnemyUnit, tile: &DynamicTile) -> Option<Vec<u8>> {
    let position = tile.position;
    if !processing_payload(tile)
        && tile
            .payload
            .as_deref()
            .is_some_and(|inner| cargo_fits(carrier.unit_type, &carrier.payloads, inner))
    {
        let current = |t: &DynamicTile| {
            t.identity() == tile.identity() && t.block == tile.block && t.team == tile.team
        };
        let inner = world
            .tiles
            .get_mut(&position)
            .filter(|t| current(t) && !processing_payload(t))?
            .payload
            .take()?;
        if let Some(inner) = try_load(world, carrier, inner) {
            if let Some(mut t) = world
                .tiles
                .get_mut(&position)
                .filter(|t| current(t) && t.payload.is_none())
            {
                t.payload = Some(inner);
            }
            return None;
        }
        // Only lifting the inner payload consumes a pitch draw.
        world.game_state.extras.destruction.lock().rand.next_float();
        return encode_picked_build_payload_frame(carrier.id, position, false).ok();
    }
    if !building_can_pickup(world, tile, carrier) {
        return None;
    }
    let mut detached = building_placement::detach_building_from_world(world, position)?;
    super::power::carried::detached(world, tile, &mut detached);
    // Carried buildings are read with readAll, including when nested in a
    // unit snapshot. Serialize the detached state without a live grid.
    if let Ok(sync) = crate::engine::save_io::write_building_all_body(&detached) {
        let payload = Box::new(CarriedPayload::Build(CarriedBuildPayload {
            version: build_payload_version(detached.block),
            tile: detached,
            sync,
        }));
        let Some(rejected) = try_load(world, carrier, payload) else {
            return encode_picked_build_payload_frame(carrier.id, position, true).ok();
        };
        let CarriedPayload::Build(build) = *rejected else {
            unreachable!()
        };
        detached = build.tile;
    }
    let _ = building_placement::attach_building_to_world(world, detached, position);
    None
}

pub(crate) fn payload_used_of(payload: &CarriedPayload) -> f32 {
    match payload {
        CarriedPayload::Unit(unit) => unit_cargo_area(unit.unit_type),
        CarriedPayload::Build(build) => {
            f32::from(crate::game::content::block_size(build.tile.block) * 8).powi(2)
        }
    }
}

/// Pickup leaves the passenger's command controller intact. The old
/// entity ID leaves the active indexes until a drop allocates a new ID.
fn take_passenger(world: &DynamicWorld, carrier: &EnemyUnit, target_id: i32) -> Option<Vec<u8>> {
    let carrier_id = carrier.id;
    let (_, mut passenger) = world.enemies.remove_if(&target_id, |_, u| {
        u.team == carrier.team
            && u.health > 0.
            && !matches!(u.authority, UnitAuthority::Player { .. })
            && unit_is_grounded(u.elevation)
            && unit_allowed_in_payloads(u.unit_type)
    })?;
    let kind = passenger.unit_type;
    let previous = passenger.restored_activity.clone();
    passenger.pack_activity(world, None);
    if let Some((_, command)) = world.unit_orders.remove(&target_id) {
        passenger.stored_order = Some(Box::new(command));
    }
    // The hold is cleared on removal, not on a rejected pickup.
    let hold = std::mem::take(&mut passenger.payloads);
    if let Some(rejected) = try_load(world, carrier, Box::new(passenger.into_passenger())) {
        let CarriedPayload::Unit(mut passenger) = *rejected else {
            unreachable!()
        };
        passenger.payloads = hold;
        if let Some(order) = passenger.stored_order.take() {
            world.unit_orders.insert(target_id, *order);
        }
        passenger.restored_activity = previous;
        world.enemies.insert(target_id, passenger);
        return None;
    }
    crate::network::combat::guidance::carried(world, kind, target_id, target_id, None);
    world.unregister_unit_group(target_id);
    detach_unit_control(world, target_id);
    // The pickup event consumes one headless sound pitch draw.
    world.game_state.extras.destruction.lock().rand.next_float();
    encode_picked_unit_payload_frame(carrier_id, target_id).ok()
}

#[test]
fn rejected_pickup_restores_the_passengers_cargo_order_and_group_slot() {
    use crate::network::buildings::payload_production::fresh_build;
    let w = super::tests::erekir_test_world();
    let quad = spawn_unit_world(&w, 23, 1, 160., 160., 0.).unwrap();
    let mega = spawn_unit_world(&w, 22, 1, 160., 160., 0.).unwrap();
    let passenger = fresh_build(&w, 1, 216).unwrap();
    {
        let mut p = w.enemies.get_mut(&mega).unwrap();
        p.elevation = 0.;
        p.payloads.push(passenger);
    }
    let mut order = fresh_command_order(mega, 0);
    order.target_x = Some(109.);
    w.unit_orders.insert(mega, order);
    let original = w.active_unit_ids();
    let selected = w.enemies.get(&quad).unwrap().clone();
    assert!(unit_cargo_area(22) <= payload_capacity(23));
    // Another pickup occupies the available space after selection.
    let full = [217, 217, 216]
        .into_iter()
        .map(|block| fresh_build(&w, 1, block).unwrap())
        .collect();
    w.enemies.get_mut(&quad).unwrap().payloads = full;
    assert!(take_passenger(&w, &selected, mega).is_none());
    assert_eq!(w.active_unit_ids(), original);
    assert_eq!(
        payload_used(&w.enemies.get(&quad).unwrap()),
        payload_capacity(23)
    );
    assert_eq!(w.unit_orders.get(&mega).unwrap().target_x, Some(109.));
    assert_eq!(payload_used(&w.enemies.get(&mega).unwrap()), 64.);
    w.enemies.get_mut(&quad).unwrap().payloads.clear();
    assert!(take_passenger(&w, &selected, mega).is_some());
    assert_eq!(w.active_unit_ids(), [quad]);
    assert!(!w.unit_orders.contains_key(&mega));
    let carrier = w.enemies.get(&quad).unwrap();
    let CarriedPayload::Unit(stowed) = &carrier.payloads[0] else {
        panic!()
    };
    assert!(stowed.payloads.is_empty());
    assert_eq!(stowed.stored_order.as_ref().unwrap().target_x, Some(109.));
}

/// Privileged unit property. New contents are created directly in the hold,
/// without removing an existing building or consuming its construction cost.
pub(crate) fn set_cargo(world: &DynamicWorld, id: i32, what: &LObject) {
    let Some(carrier) = world
        .enemies
        .get(&id)
        .map(|u| u.clone())
        .or_else(|| crate::network::combat::avatar::body(world, id))
        .or_else(|| world.observed_fall(id).map(|(u, _)| u))
    else {
        return;
    };
    let (team, kind, used, count) = (
        carrier.team,
        carrier.unit_type,
        payload_used(&carrier),
        carrier.payloads.len(),
    );
    let capacity = payload_capacity(kind);
    if capacity <= 0.
        || (count >= crate::engine::save_io::MAX_CARRIED_PAYLOADS && !matches!(what, LObject::Null))
    {
        return;
    }
    let cargo = match *what {
        LObject::Null => {
            edit_hold(world, &carrier, |hold| hold.pop().is_some());
            return;
        }
        LObject::Block(block) => {
            let spec = crate::game::content::block_placement(block);
            if !spec.can_create_payload
                || used + f32::from(spec.size * 8).powi(2) > capacity + 0.001
            {
                return;
            }
            crate::network::buildings::payload_production::fresh_build(world, team, block)
        }
        LObject::UnitType(unit) => {
            if !accepts_passenger(kind)
                || !unit_allowed_in_payloads(unit)
                || used + unit_cargo_area(unit) > capacity + 0.001
            {
                return;
            }
            let source = DynamicTile {
                team,
                position: -1,
                ..Default::default()
            };
            super::factories::new_passenger(world, &source, unit).map(CarriedPayload::Unit)
        }
        _ => return,
    };
    if let Some(load) = cargo {
        try_load(world, &carrier, Box::new(load));
    }
}

fn accepts_passenger(kind: i16) -> bool {
    // Erekir core ships can transport buildings only.
    !matches!(kind, 58..=60) && payload_capacity(kind) > 0.
}

/// P0-10: `InputHandler.requestUnitPayload`. No admin gate in 158.1.
pub(crate) fn apply_request_unit_payload(
    world: &DynamicWorld,
    player: &SessionPlayer,
    target_id: i32,
) -> Vec<Vec<u8>> {
    let Some(carrier) = payload_carrier(world, player) else {
        return Vec::new();
    };
    if payload_capacity(carrier.unit_type) <= 0.0 {
        return Vec::new();
    }
    let Some(target) = world.enemies.get(&target_id).map(|unit| unit.clone()) else {
        return Vec::new();
    };
    if !accepts_passenger(carrier.unit_type)
        || carrier.payloads.len() >= crate::engine::save_io::MAX_CARRIED_PAYLOADS
        || !unit_allowed_in_payloads(target.unit_type)
        || matches!(
            target.authority,
            crate::network::world::UnitAuthority::Player { .. }
        )
        || !unit_is_grounded(target.elevation)
        || target.team != carrier.team
        || target.id == carrier.id
    {
        return Vec::new();
    }
    let range = unit_hit_size(carrier.unit_type) * 2.0 + unit_hit_size(target.unit_type) * 2.0;
    if (carrier.x - target.x).hypot(carrier.y - target.y) > range {
        return Vec::new();
    }
    let area = unit_cargo_area(target.unit_type);
    if payload_used(&carrier) + area > payload_capacity(carrier.unit_type) + 0.001 {
        return Vec::new();
    }
    take_passenger(world, &carrier, target_id)
        .into_iter()
        .collect()
}

pub(crate) fn payload_unit_drop_jitter(world: &DynamicWorld) -> (f32, f32) {
    let mut state = world.game_state.extras.destruction.lock();
    let len = state.rand.next_float() * 2.;
    let angle = state.rand.next_float() * std::f32::consts::TAU;
    (
        crate::game::arc_cos(angle) * len,
        crate::game::arc_sin(angle) * len,
    )
}

/// PayloadComp.dropUnit returns a unit already counted against the cap.
/// Drops from a carrier allow small units to stack. Only two or more large
/// grounded neighbours prevent release, regardless of team or leg layer.
pub(crate) fn drop_passenger(
    world: &DynamicWorld,
    carrier: &EnemyUnit,
    mut unit: EnemyUnit,
) -> Option<i32> {
    let (dx, dy) = payload_unit_drop_jitter(world);
    let (x, y) = (carrier.x + dx, carrier.y + dy);
    if !crate::network::combat::collision_position_passable(world, &unit, x, y) {
        return None;
    }
    let size = crate::game::content::unit_movement(unit.unit_type).hit_size * 0.7;
    let overlap = world
        .enemies
        .iter()
        .filter(|other| {
            let hit = crate::game::content::unit_movement(other.unit_type).hit_size;
            unit_is_grounded(other.elevation)
                && hit > 14.0
                && intersects_unit_box(carrier.x, carrier.y, size, other, hit)
        })
        .take(2)
        .count();
    if overlap > 1 {
        return None;
    }

    let previous = unit.id;
    let live = unit.live_output();
    if live {
        // UnitPayload.dump adds a new passenger once. PayloadComp.dropUnit
        // always gives it a fresh ID, even when the original is still added.
        let (_, current) = world.enemies.remove_if(&previous, |_, u| {
            u.team == unit.team && u.unit_type == unit.unit_type && u.health > 0.
        })?;
        unit = current;
        unit.pack_activity(world, None);
        world.clear_unit_runtime(previous);
        if let Some((_, order)) = world.unit_orders.remove(&previous) {
            unit.stored_order = Some(Box::new(order));
        }
    }
    unit.id = world.next_entity_id();
    unit.x = x;
    unit.y = y;
    unit.rotation = carrier.rotation;
    if live {
        world.unit_group_order.lock().rekey(previous, unit.id);
        world.strategy.synced.rekey_unit(previous, unit.id);
        world
            .game_state
            .extras
            .physics
            .lock()
            .rekey(previous, unit.id);
        if let UnitAuthority::Player { player_id } = unit.authority {
            for mut s in world.player_sessions.iter_mut() {
                if s.id == player_id && s.controlled_unit == ControlledUnit::Standard(previous) {
                    s.controlled_unit = ControlledUnit::Standard(unit.id);
                }
            }
        }
    } else if !matches!(unit.authority, UnitAuthority::Logic { .. }) {
        unit.authority = default_unit_authority(world, &unit);
    }
    let restore_order = !live
        || matches!(unit.authority, UnitAuthority::Command)
        || unit.stored_order.is_some() && !matches!(unit.authority, UnitAuthority::Player { .. });
    let mut order = unit
        .stored_order
        .take()
        .map(|order| *order)
        .unwrap_or_else(|| fresh_command_order(unit.id, default_unit_command(unit.unit_type)));
    order.unit_id = unit.id;
    unit.unpack_activity(world);
    crate::network::combat::guidance::released(world, previous, &unit);
    crate::network::units::initial_legs(world, &unit, true);
    world.register_body(&unit);
    if restore_order {
        world.unit_orders.insert(unit.id, order);
    }
    let id = unit.id;
    world.publish_passenger(unit);
    // Keep the next passenger's offset in sync with the headless drop sound.
    world.game_state.extras.destruction.lock().rand.next_float();
    Some(id)
}

/// P0-10: `InputHandler.requestDropPayload` — clamp to 4 tiles, never reject
/// solely for distance.
pub(crate) fn apply_request_drop_payload(
    world: &DynamicWorld,
    player: &SessionPlayer,
    x: f32,
    y: f32,
) -> Vec<Vec<u8>> {
    if player_is_dead(world, player) {
        return Vec::new();
    }
    let Some(mut carrier) = payload_carrier(world, player) else {
        return Vec::new();
    };
    if carrier.payloads.is_empty() {
        return Vec::new();
    }
    let mut dx = x - carrier.x;
    let mut dy = y - carrier.y;
    let limit = 32.0;
    let len = dx.hypot(dy);
    if len > limit && len > 0.0 {
        dx *= limit / len;
        dy *= limit / len;
    }
    let cx = carrier.x + dx;
    let cy = carrier.y + dy;
    // InputHandler.payloadDropped temporarily places the carrier at the
    // clamped click position, also when landing on a payload acceptor.
    carrier.x = cx;
    carrier.y = cy;
    drop_last(world, &carrier).map_or_else(Vec::new, |result| result.frames)
}

pub(crate) struct DropAttempt {
    pub frames: Vec<Vec<u8>>,
    pub dropped: bool,
    pub placement: Option<building_placement::PlacementChanges>,
}

/// Player clicks, logic and CommandAI all announce the attempt. Only a
/// successful handoff or placement removes the top payload.
pub(crate) fn drop_last(world: &DynamicWorld, carrier: &EnemyUnit) -> Option<DropAttempt> {
    let payload = carrier.payloads.last()?;
    let frame = encode_payload_dropped_frame(carrier.id, carrier.x, carrier.y).ok()?;
    let mut placement = None;
    let mut released = None;
    let dropped = if insert_into_payload_conveyor(world, carrier, payload) {
        world.game_state.extras.destruction.lock().rand.next_float();
        true
    } else {
        match payload {
            CarriedPayload::Unit(unit) => {
                released = drop_passenger(world, carrier, unit.clone());
                released.is_some()
            }
            CarriedPayload::Build(build) => {
                placement = drop_carried_build(world, carrier, build.clone());
                placement.is_some()
            }
        }
    };
    if dropped {
        edit_hold(world, carrier, |hold| hold.pop().is_some());
    }
    // The nested cap rejection is sent before the outer payloadDropped
    // call. Resolve it after the hold edit so the passenger counts once.
    let mut frames = Vec::new();
    if let Some(notice) =
        released.and_then(|id| crate::network::combat::limits::passenger(world, id))
    {
        frames.push(notice);
    }
    frames.push(frame);
    Some(DropAttempt {
        frames,
        dropped,
        placement,
    })
}

fn active_carrier(world: &DynamicWorld, id: i32) -> Option<EnemyUnit> {
    world
        .enemies
        .get(&id)
        .map(|u| u.clone())
        .or_else(|| world.descending_controller(id))
}

/// ucontrol payDrop uses the carrier's current position.
pub(crate) fn logic_unit_drop_payload(
    world: &DynamicWorld,
    carrier_id: i32,
) -> Option<Vec<Vec<u8>>> {
    let carrier = active_carrier(world, carrier_id)?;
    if payload_capacity(carrier.unit_type) <= 0. {
        return None;
    }
    drop_last(world, &carrier).map(|result| result.frames)
}

/// ucontrol payTake units branch (desktop 159.7 LExecutor.java:416-422):
/// pick up the closest grounded same-team AI unit that fits the hold
/// (`Units.closest(team, x, y, hitSize * 2, ...)` plus the predicate's own
/// `u.within(unit, u.hitSize + unit.hitSize * 1.2f)` bound). Returns the
/// `pickedUnitPayload` frame when a unit was picked up.
pub(crate) fn logic_unit_pickup_unit(world: &DynamicWorld, carrier_id: i32) -> Option<Vec<u8>> {
    pickup_nearest(world, carrier_id, 1.2)
}

pub(crate) fn pickup_nearest(world: &DynamicWorld, carrier_id: i32, reach: f32) -> Option<Vec<u8>> {
    use crate::network::units::nearby::{order, Entry};
    let carrier = active_carrier(world, carrier_id)?;
    if !accepts_passenger(carrier.unit_type)
        || carrier.payloads.len() >= crate::engine::save_io::MAX_CARRIED_PAYLOADS
    {
        return None;
    }
    let size = unit_hit_size(carrier.unit_type);
    let room = payload_capacity(carrier.unit_type) - payload_used(&carrier) + 0.001;
    let mut entries = Vec::new();
    for id in world.active_unit_ids() {
        if let Some(t) = world
            .enemies
            .get(&id)
            .filter(|t| t.team == carrier.team && t.health > 0.)
        {
            let hit = unit_hit_size(t.unit_type);
            let can = id != carrier.id
                && unit_is_grounded(t.elevation)
                && !matches!(t.authority, UnitAuthority::Player { .. })
                && unit_allowed_in_payloads(t.unit_type)
                && hit * hit <= room;
            entries.push(Entry {
                x: t.x,
                y: t.y,
                size: hit,
                value: (id, can),
            });
        }
    }
    let mut best = None;
    let mut limit = f32::INFINITY;
    for t in order(world, entries) {
        let (id, can) = t.value;
        if !can {
            continue;
        }
        let (dx, dy) = (t.x - carrier.x, t.y - carrier.y);
        let d2 = dx * dx + dy * dy;
        let bound = (t.size + size * reach).min(size * 2. + t.size * 0.5);
        if d2 < bound * bound && d2 < limit && !unit_is_player_controlled(world, id) {
            best = Some(id);
            limit = d2;
        }
    }
    take_passenger(world, &carrier, best?)
}

/// ucontrol payTake buildings branch (desktop 159.7 LExecutor.java:423-441):
/// take the payload held by the same-team building under the unit, or pick
/// up the whole building itself. Returns the `pickedBuildPayload` frame.
pub(crate) fn logic_unit_pickup_building(world: &DynamicWorld, carrier_id: i32) -> Option<Vec<u8>> {
    pickup_underneath(world, carrier_id, false)
}

pub(crate) fn pickup_underneath(
    world: &DynamicWorld,
    carrier_id: i32,
    derelict: bool,
) -> Option<Vec<u8>> {
    let carrier = active_carrier(world, carrier_id)?;
    let capacity = payload_capacity(carrier.unit_type);
    if capacity <= 0.0 {
        return None;
    }
    let position = (crate::network::combat::world_to_tile(carrier.x) << 16)
        | (crate::network::combat::world_to_tile(carrier.y) & 0xffff);
    let tile = dynamic_at(world, position)
        .filter(|t| t.team == carrier.team || (derelict && t.team == 0))?;
    take_building(world, &carrier, &tile)
}

pub(crate) fn encode_payload_dropped_frame(
    unit_id: i32,
    x: f32,
    y: f32,
) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::Writes;

    let mut payload = Vec::with_capacity(13);
    payload.write_b(2)?;
    payload.write_i(unit_id)?;
    payload.write_f(x)?;
    payload.write_f(y)?;
    frame_generated_packet(PAYLOAD_DROPPED_PACKET_ID, &payload, false)
}
