//! Block rotation / tile-config / factory-command wire application. The
//! listener adapter re-exports these through crate::network::listener::*.

pub(crate) mod interaction;
use std::collections::VecDeque;
use std::sync::atomic::Ordering;

use crate::network::world::{DynamicTile, DynamicWorld, SessionPlayer};

use crate::network::buildings::construction::{block_footprint, dynamic_at};
use crate::network::buildings::{
    config as building_config, logic_io, placement as building_placement, power as power_nodes,
    processor,
};
use crate::network::decoders::decode_unit_command_config;
use crate::network::economy::payload::decode_constructor_recipe;
use crate::network::protocol::*;
use crate::network::wire::auth::player_team;
use crate::network::wire::encode::frame_generated_packet;

/// Units.canInteract permits an unowned building or an editor action.
/// The player team is independent of the currently controlled body.
fn can_interact(player: &SessionPlayer, w: &DynamicWorld, tile: &DynamicTile) -> bool {
    tile.block != 0
        && (tile.team == 0 || tile.team == player_team(w, player) || w.wave_rules.read().editor)
}

pub(crate) fn apply_rotate_block(
    player: &SessionPlayer,
    world: &DynamicWorld,
    requested_position: i32,
    direction: bool,
) -> Option<i32> {
    let tile = dynamic_at(world, requested_position)?;
    if !can_interact(player, world, &tile) {
        return None;
    }
    rotate_authorized(world, &tile, direction)
}

pub(crate) fn rotate_authorized(
    world: &DynamicWorld,
    tile: &DynamicTile,
    direction: bool,
) -> Option<i32> {
    let mut live = world.tiles.get_mut(&tile.position).filter(|current| {
        current.identity() == tile.identity()
            && current.team == tile.team
            && current.block == tile.block
    })?;
    live.rotation = if direction {
        live.rotation.wrapping_add(1) % 4
    } else {
        live.rotation.wrapping_add(3) % 4
    };
    drop(live);
    building_placement::after_rotation(world, tile);
    Some(tile.position)
}

pub(crate) fn encode_rotate_block_frame(
    player: &SessionPlayer,
    position: i32,
    direction: bool,
) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::Writes;

    let mut payload = Vec::with_capacity(9);
    payload.write_i(player.id)?;
    payload.write_i(position)?;
    payload.write_bool(direction)?;
    frame_generated_packet(ROTATE_BLOCK_PACKET_ID, &payload, false)
}

pub(crate) fn valid_tile_config(block: i16, config: &[u8]) -> bool {
    match block {
        // Unit factories accept either a plan index or the UnitType content itself.
        377..=379 => {
            factory_plan_deselected(config)
                || unit_factory_plan(block, config).is_some()
                || decode_unit_command_config(config).is_some()
        }
        // Fabricators have a fixed recipe but still take a command.
        380..=383 | 386..=392 => decode_unit_command_config(config).is_some(),
        399 | 401 => {
            config == [0]
                || matches!(config,[5,kind @ (1|6),h,l] if crate::game::content::valid_content_id(*kind,i16::from_be_bytes([*h,*l])))
        }
        406 | 407 => config == [0] || decode_constructor_recipe(block, config).is_some(),
        // Sorter, Inverted Sorter and Unloader accept an Item or null.
        264 | 265 | 270 | 274 | 278 | 280 | 282 => {
            config == [0]
                || matches!(
                    config,
                    [5, 0, high, low]
                        if (0..22).contains(&i16::from_be_bytes([*high, *low]))
                )
        }
        // PowerNode registers Integer and Point2[]. The older single
        // Point2 form remains readable by Oxide's saved-state importer.
        id if power_nodes::is_power_node(id) => {
            config.first() != Some(&7) && power_nodes::valid_configuration(config)
        }
        // Item/liquid bridges and Mass Driver accept an absolute integer or relative Point2.
        262 | 263 | 271 | 293 | 294 | 402 | 403 => {
            matches!(config, [1, _, _, _, _] | [7, _, _, _, _, _, _, _, _])
        }
        // Door (228) / DoorLarge (229): TypeIO Boolean (tag 10). Tapping
        // sends configure(!open) (Door.java:148-154). AutoDoor (239) has no
        // tap config — it is server-toggled via AutoDoorToggleCallPacket.
        228 | 229 => matches!(
            config,
            [building_config::TYPEIO_BOOLEAN, 0] | [building_config::TYPEIO_BOOLEAN, 1]
        ),
        // A historical Oxide boolean occupied two bytes with tag 1.
        431 | 446 => matches!(config, [1 | 10, 0 | 1]),
        430 | 442 | 445 => logic_io::message_config(block, config).is_some(),
        440 | 441 => logic_io::valid_canvas(block, config),
        // Processor program, link toggle, or privileged display tag.
        432..=434 | 443 => processor::links::valid_config(block, config),
        // Sandbox source selection is a nullable typed Content object.
        412 | 428 => building_config::selected_item(config).is_some(),
        419 => crate::network::buildings::dummy::valid_config(config),
        420 => matches!(config, [1, _, _, _, _]),
        414 => building_config::selected_liquid(config).is_some(),
        416 => {
            config == [0] || crate::network::buildings::payload_source::selected(config).is_some()
        }
        _ => false,
    }
}

pub(crate) fn unit_factory_plan(block: i16, config: &[u8]) -> Option<(i16, i16)> {
    let units: &[i16] = match block {
        377 => &[0, 10, 5], // Dagger, Crawler, Nova
        378 => &[15, 20],   // Flare, Mono
        379 => &[25, 30],   // Risso, Retusa
        // Erekir fabricators are configurable=false with a single plan.
        386 => &[38],
        387 => &[49],
        388 => &[43],
        _ => return None,
    };
    let plan_config = config
        .iter()
        .position(|byte| *byte == FACTORY_COMMAND_MARKER)
        .map_or(config, |index| &config[..index]);
    let index = match plan_config {
        [1, a, b, c, d] => i32::from_be_bytes([*a, *b, *c, *d]),
        // TypeIO Content: tag, ContentType.unit, signed content ID.
        [5, 6, high, low] => {
            let unit = i16::from_be_bytes([*high, *low]);
            return units
                .iter()
                .position(|candidate| *candidate == unit)
                .and_then(|index| i16::try_from(index).ok())
                .map(|index| (index, unit));
        }
        _ => return None,
    };
    usize::try_from(index)
        .ok()
        .and_then(|index| units.get(index).copied().map(|unit| (index as i16, unit)))
}

fn factory_plan_bytes(config: &[u8]) -> &[u8] {
    config
        .iter()
        .position(|byte| *byte == FACTORY_COMMAND_MARKER)
        .map_or(config, |index| &config[..index])
}

/// Resolve the same effective plan for simulation and writeSync. An explicit
/// deselect/invalid selection must not reappear as plan zero on the client.
pub(crate) fn resolved_unit_factory_plan(block: i16, config: &[u8]) -> Option<(i16, i16)> {
    if factory_plan_deselected(config) {
        return None;
    }
    if matches!(block, 386..=388) {
        return unit_factory_plan(block, &[1, 0, 0, 0, 0]);
    }
    unit_factory_plan(block, config).or_else(|| {
        if factory_plan_configured(config) {
            None
        } else {
            unit_factory_plan(block, &[1, 0, 0, 0, 0])
        }
    })
}

pub(crate) fn factory_plan_config(plan: i16) -> Vec<u8> {
    let mut config = vec![1]; // TypeIO Integer
    config.extend_from_slice(&i32::from(plan).to_be_bytes());
    config
}

/// TypeIO Integer -1: explicit UnitFactory plan deselect (ASTRA F03).
pub(crate) fn factory_plan_deselected(config: &[u8]) -> bool {
    matches!(factory_plan_bytes(config), [1, 255, 255, 255, 255])
}

/// A plan index or unit Content object was actually sent (not created() default).
pub(crate) fn factory_plan_configured(config: &[u8]) -> bool {
    matches!(factory_plan_bytes(config), [1, _, _, _, _] | [5, 6, _, _])
}

pub(crate) fn configured_unit_command(tile: &DynamicTile) -> Option<u8> {
    if matches!(tile.block, 377..=379 | 386..=388) {
        // P0-10: typed field is authoritative; the legacy `[254, command]`
        // suffix inside config is only read for tiles that predate the
        // separation (loaded from old checkpoints before migration).
        // Erekir fabricators 386-388 share UnitFactoryBuild.command and the
        // spawn path (`spawn_factory_unit`); they are configurable=false for
        // plan selection only.
        tile.factory_command.or_else(|| {
            tile.config
                .windows(2)
                .find_map(|bytes| (bytes[0] == FACTORY_COMMAND_MARKER).then_some(bytes[1]))
                .filter(|command| *command <= 9)
        })
    } else if matches!(tile.block, 380..=383|389..=392) {
        tile.factory_command
            .filter(|id| *id <= 9)
            .or_else(|| decode_unit_command_config(&tile.config).flatten())
    } else {
        None
    }
}

pub(crate) fn apply_tile_config(
    player: &SessionPlayer,
    world: &DynamicWorld,
    requested_position: i32,
    config: &[u8],
) -> bool {
    let Some(tile) = dynamic_at(world, requested_position) else {
        return false;
    };
    if !can_interact(player, world, &tile) {
        return false;
    }
    apply_authorized_config(world, &tile, config)
}

/// Network and processor requests can name a valid UnitType that has no
/// recipe here, or an out-of-range integer. The saved selection is -1 in
/// both cases. Keep the original request until the order is resolved.
pub(crate) fn apply_live_config(world: &DynamicWorld, tile: &DynamicTile, input: &[u8]) -> bool {
    let foreign_plan = matches!(tile.block, 377..=379)
        && unit_factory_plan(tile.block, input).is_none()
        && match input {
            [1, _, _, _, _] => true,
            [5, 6, hi, lo] => {
                crate::game::content::valid_content_id(6, i16::from_be_bytes([*hi, *lo]))
            }
            _ => false,
        };
    if foreign_plan {
        configure(world, tile, &factory_plan_config(-1), input)
    } else {
        apply_authorized_config(world, tile, input)
    }
}

fn select_plan(tile: &mut DynamicTile, config: &[u8], input: &[u8]) -> bool {
    let previous = resolved_unit_factory_plan(tile.block, &tile.config);
    let next = unit_factory_plan(tile.block, config);
    let prior = configured_unit_command(tile);
    let mut changed = tile.config != config;
    // The integer overload compares the original index. The UnitType
    // overload checks the resolved index and the requested unit's orders.
    let reset = match input {
        [1, a, b, c, d] => {
            i32::from_be_bytes([*a, *b, *c, *d])
                != previous.map_or(-1, |(index, _)| i32::from(index))
        }
        _ => previous != next,
    };
    let command = if reset {
        let unit = match input {
            [5, 6, hi, lo] => Some(i16::from_be_bytes([*hi, *lo])),
            _ => next.map(|(_, kind)| kind),
        };
        changed |= tile.production_progress != 0.;
        tile.production_progress = 0.;
        prior.filter(|cmd| {
            unit.and_then(crate::game::unit_types::unit_stats)
                .is_some_and(|s| *cmd < 32 && s.commands & (1 << *cmd) != 0)
        })
    } else {
        prior
    };
    tile.factory_command = command;
    if changed {
        tile.config.clear();
        tile.config.extend_from_slice(config);
    }
    changed || command != prior
}

/// Called after the player interaction gate or a processor link check.
/// Configuration types and live world restrictions apply to both callers.
pub(crate) fn apply_authorized_config(
    world: &DynamicWorld,
    tile: &DynamicTile,
    config: &[u8],
) -> bool {
    configure(world, tile, config, config)
}

fn configure(world: &DynamicWorld, tile: &DynamicTile, config: &[u8], input: &[u8]) -> bool {
    if !valid_tile_config(tile.block, config) {
        return false;
    }
    if tile.block == 428 && !crate::network::buildings::landing::allowed(world, tile.team, config) {
        return false;
    }
    if tile.block == 416 && !crate::network::buildings::payload_source::allowed(world, config) {
        return false;
    }
    if matches!(tile.block, 406 | 407)
        && config != [0]
        && !crate::network::buildings::payload_production::allowed(world, tile.block, config)
    {
        return false;
    }
    if matches!(tile.block, 445 | 446) {
        let rules = world.wave_rules.read();
        if !rules.editor && !rules.allow_edit_world_processors {
            return false;
        }
    }
    if processor::budget(tile.block) > 0 {
        return processor::links::apply_config(world, tile, config);
    }
    if matches!(tile.block, 228 | 229) {
        return apply_manual_door_config(world, tile.position, config);
    }
    let wave = (tile.block == 419).then(|| world.wave_rules.read().wave_team);
    let power_node = power_nodes::is_power_node(tile.block);
    let Some(mut live) = world.tiles.get_mut(&tile.position).filter(|b| {
        b.identity() == tile.identity() && b.block == tile.block && b.team == tile.team
    }) else {
        return false;
    };
    if let Some(team) = wave {
        return crate::network::buildings::dummy::configure(&mut live, team, config);
    }
    if matches!(live.block,377..=383|386..=392) {
        if let Some(command) = decode_unit_command_config(config) {
            // P0-10: the factory command lives in the typed field, never in
            // `config`; the legacy marker suffix (if any) is dropped here so
            // the next checkpoint serializes a clean TypeIO object.
            let previous = configured_unit_command(&live);
            if previous == command {
                return false;
            }
            let marker = live
                .config
                .iter()
                .position(|byte| *byte == FACTORY_COMMAND_MARKER);
            if let Some(index) = marker {
                live.config.truncate(index);
            }
            live.factory_command = command;
            if matches!(live.block,380..=383|389..=392) {
                live.config = config.to_vec();
            }
            return true;
        }
    }
    if power_node {
        // A valid request can name an absent or unreachable peer. Accept
        // and relay it, but only persist the links the node actually made.
        let submitted = live.config != config;
        drop(live);
        return power_nodes::apply_configuration(world, tile.position, config) || submitted;
    }
    if matches!(live.block, 377..=379) {
        return select_plan(&mut live, config, input);
    }
    if live.config == config {
        return false;
    }
    if live.block == 420 {
        let Some(color) = building_config::integer(config) else {
            return false;
        };
        live.light_color = color;
    }
    if live.block == 416 {
        live.payload = None;
    }
    if matches!(live.block, 406 | 407) && config != [0] {
        live.production_progress = 0.0;
    }
    if matches!(live.block, 431 | 446) {
        match config {
            [1, value] | [10, value] => live.enabled = *value != 0,
            _ => {}
        }
    }
    if matches!(live.block, 430 | 442 | 445) {
        live.message = logic_io::message_config(live.block, config);
    }
    live.config.clear();
    live.config.extend_from_slice(config);
    true
}

pub(crate) fn encode_tile_config_frame(
    player: &SessionPlayer,
    position: i32,
    config: &[u8],
) -> std::io::Result<Vec<u8>> {
    encode_tile_config_broadcast(player.id, position, config)
}

/// Server-initiated TileConfig (round 74f): the 158.1 client only
/// activates/merges power-node graphs through the PowerNode config handler
/// (Building.add never runs for update=false nodes), so autolink/sweep
/// changes must be pushed as a TileConfig broadcast — snapshots alone leave
/// the client-side node at "+0/s" and its linked machines unpowered.
pub(crate) fn encode_tile_config_broadcast(
    player_id: i32,
    position: i32,
    config: &[u8],
) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::Writes;

    let mut payload = Vec::with_capacity(8 + config.len());
    payload.write_i(player_id)?; // server-to-client packets include the configuring player.
    payload.write_i(position)?;
    payload.extend_from_slice(config);
    frame_generated_packet(TILE_CONFIG_PACKET_ID, &payload, false)
}

/// Publishes the canonical configs produced by the shared placement lifecycle.
/// PowerNode links written only through BlockSnapshot do not cause the 158.1
/// client to merge/reflow its local PowerGraph.
pub(crate) fn broadcast_placement_power_configs(
    out: &dyn crate::network::outbound::FrameEmit,
    actor_id: i32,
    changes: &building_placement::PlacementChanges,
) -> std::io::Result<()> {
    for (position, config) in &changes.power_node_configs {
        out.broadcast(encode_tile_config_broadcast(actor_id, *position, config)?);
    }
    Ok(())
}

fn typeio_boolean(config: &[u8]) -> Option<bool> {
    match config {
        [building_config::TYPEIO_BOOLEAN, 0] => Some(false),
        [building_config::TYPEIO_BOOLEAN, 1] => Some(true),
        _ => None,
    }
}

fn door_occupied(world: &DynamicWorld, tile: &DynamicTile) -> Vec<i32> {
    if !tile.occupied.is_empty() {
        tile.occupied.clone()
    } else {
        block_footprint(world, tile.position, tile.block).unwrap_or_else(|| vec![tile.position])
    }
}

fn tiles_share_edge(left: &[i32], right: &[i32]) -> bool {
    left.iter().any(|a| {
        let ax = *a >> 16;
        let ay = *a as i16 as i32;
        right.iter().any(|b| {
            let bx = *b >> 16;
            let by = *b as i16 as i32;
            (ax - bx).abs() + (ay - by).abs() == 1
        })
    })
}

fn door_chain(world: &DynamicWorld, origin: i32) -> Vec<i32> {
    let Some(start) = world.tiles.get(&origin) else {
        return Vec::new();
    };
    if !matches!(start.block, 228 | 229) {
        return vec![origin];
    }
    let team = start.team;
    drop(start);
    let candidates: Vec<(i32, Vec<i32>)> = world
        .tiles
        .iter()
        .filter(|tile| matches!(tile.block, 228 | 229) && tile.team == team)
        .map(|tile| (tile.position, door_occupied(world, &tile)))
        .collect();
    let Some(start_occupied) = candidates
        .iter()
        .find(|(position, _)| *position == origin)
        .map(|(_, occupied)| occupied.clone())
    else {
        return vec![origin];
    };
    let mut seen = std::collections::HashSet::new();
    let mut ordered = Vec::new();
    let mut queue = VecDeque::new();
    seen.insert(origin);
    ordered.push(origin);
    queue.push_back((origin, start_occupied));
    while let Some((_, occupied)) = queue.pop_front() {
        for (position, other_occupied) in &candidates {
            if seen.contains(position) {
                continue;
            }
            if !tiles_share_edge(&occupied, other_occupied) {
                continue;
            }
            seen.insert(*position);
            ordered.push(*position);
            queue.push_back((*position, other_occupied.clone()));
        }
    }
    ordered
}

/// Core avatars fly. Grounded possessed units are present in the unit map.
fn units_overlap_building(world: &DynamicWorld, position: i32, block: i16) -> bool {
    let (x, y) = crate::network::economy::building_center(position, block);
    let half = f32::from(crate::game::content::block_size(block)) * 4.;
    world.enemies.iter().any(|u| {
        let movement = crate::game::content::unit_movement(u.unit_type);
        let limit = half + (movement.hit_size * 0.66).min(7.8) * 0.5;
        crate::network::units::unit_is_grounded(u.elevation)
            && !movement.allow_leg_step
            && (u.x - x).abs() < limit
            && (u.y - y).abs() < limit
    })
}

/// Logic toggles share the cooldown across a connected chain. The server
/// checks the requested door before consuming the interval, then skips any
/// occupied neighbours when applying a close.
pub(crate) fn control_door(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    tile: &DynamicTile,
    open: bool,
) -> bool {
    use crate::network::buildings::data::BuildingData;
    if !matches!(tile.block, 228 | 229)
        || tile.door_open == open
        || !open && units_overlap_building(world, tile.position, tile.block)
    {
        return false;
    }
    let Some(anchor) = door_chain(world, tile.position).into_iter().min() else {
        return false;
    };
    let now = *world.game_state.simulation_time.read();
    {
        let Some(mut root) = world
            .tiles
            .get_mut(&anchor)
            .filter(|t| matches!(t.block, 228 | 229) && t.team == tile.team)
        else {
            return false;
        };
        let last = match root.building_data.as_deref() {
            Some(BuildingData::DoorTimer(time)) => *time,
            _ => 0.,
        };
        if now >= last && now - last < 80. {
            return false;
        }
        root.building_data = Some(Box::new(BuildingData::DoorTimer(now)));
    }
    let config = [building_config::TYPEIO_BOOLEAN, u8::from(open)];
    if !apply_manual_door_config(world, tile.position, &config) {
        return false;
    }
    if let Ok(frame) = encode_tile_config_broadcast(-1, tile.position, &config) {
        out.broadcast(frame);
    }
    true
}

fn apply_manual_door_config(world: &DynamicWorld, origin: i32, config: &[u8]) -> bool {
    let Some(open) = typeio_boolean(config) else {
        return false;
    };
    let chain = door_chain(world, origin);
    let mut changed = false;
    for position in chain {
        let Some(tile) = world.tiles.get(&position) else {
            continue;
        };
        if tile.door_open == open {
            continue;
        }
        let block = tile.block;
        drop(tile);
        if !open && units_overlap_building(world, position, block) {
            continue;
        }
        if let Some(mut live) = world.tiles.get_mut(&position) {
            live.door_open = open;
            live.config.clear();
            live.config.extend_from_slice(config);
            drop(live);
            crate::network::buildings::placement::repack_door(world, position, block, open);
            changed = true;
        }
    }
    if changed {
        world.navigation_revision.fetch_add(1, Ordering::Relaxed);
    }
    changed
}
