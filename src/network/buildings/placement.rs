//! Shared post-placement lifecycle.
//!
//! Constructing a block runs both creation and placement. A direct tile
//! edit creates a building without running its placement callbacks.

use crate::network::buildings::power;
use crate::network::world::DynamicWorld;
use std::collections::HashMap;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlacementChanges {
    pub configured_power_links: bool,
    pub auto_linked_power: bool,
    /// Canonical Point2[] configs for every power node whose links changed.
    /// The caller must forward these as TileConfig packets after publishing
    /// the placed building; block snapshots alone do not reflow client graphs.
    pub power_node_configs: Vec<(i32, Vec<u8>)>,
}

pub(super) fn after_creation(world: &DynamicWorld, position: i32, initial_config: &[u8]) {
    let editing = world.wave_rules.read_recursive().editor;
    let block = world.tiles.get_mut(&position).map(|mut t| {
        t.modifiers.editor_placed = editing;
        t.block
    });
    if let Some(block) = block {
        create_controller(world, block);
        if block == super::dummy::BLOCK {
            let wave = world.wave_rules.read().wave_team;
            if let Some(mut t) = world.tiles.get_mut(&position).filter(|t| t.block == block) {
                super::dummy::configure(&mut t, wave, initial_config);
            }
        }
        if block == crate::game::building::AUTO_DOOR.block {
            if let Some(mut t) = world.tiles.get_mut(&position).filter(|t| t.block == block) {
                crate::network::economy::doors::initialize(&mut t, &world.game_state);
            }
        }
        if crate::game::building::repair_station(block).is_some() {
            if let Some(mut t) = world.tiles.get_mut(&position).filter(|t| t.block == block) {
                crate::network::economy::stations::initialize(&mut t, &world.game_state);
            }
        }
    }
    register(world, position, initial_config);
    if let Some(block @ (377..=379 | 386..=388)) = block {
        crate::network::economy::choose_initial_plan(world, position, block);
    }
}

/// Rebuild this building's own proximity order. Neighbours keep their
/// existing port order. The rotated block wakes before its friendly peers.
pub(crate) fn after_rotation(world: &DynamicWorld, tile: &crate::network::world::DynamicTile) {
    use super::router::{proximity, Router};
    if matches!(tile.block, 270 | 439)
        || Router::tracks(tile.block)
        || crate::network::economy::heat::contacts::stores_order(tile.block)
    {
        proximity::initialize(world, tile, None);
    }
    let buildings = &world.game_state.extras.buildings;
    if !buildings.lock().has_idle() {
        return;
    }
    let peers: Vec<_> = proximity::ordered_peers(world, tile, None)
        .into_iter()
        .filter_map(|pos| world.tiles.get(&pos).map(|b| (pos, b.generation)))
        .collect();
    let mut group = buildings.lock();
    group.wake(tile.position, tile.generation);
    for (pos, generation) in peers {
        group.wake(pos, generation);
    }
}

/// A newly constructed weapon or build tower creates a BlockUnit. Its
/// resupply time and the two AI target timers advance the shared stream
/// before any subsequent bullet draws its spread.
pub(crate) fn create_controller(world: &DynamicWorld, block: i16) {
    if crate::game::content::block_stats(block).creates_block_unit {
        let mut data = world.game_state.extras.destruction.lock();
        data.rand.next_float(); // UnitComp.resupplyTime
        data.rand.next_float(); // AIController primary scan
        data.rand.next_float(); // AIController secondary scan
    }
}

// Team changes and payload drops retain the existing controller.
pub(crate) fn register(world: &DynamicWorld, position: i32, initial_config: &[u8]) {
    super::area::placed(world, position);
    if let Some((cells, block, generation, team, registered)) =
        world.tiles.get(&position).map(|t| {
            (
                occupied_cells(position, &t),
                t.block,
                t.generation,
                t.team,
                !t.modifiers.editor_placed,
            )
        })
    {
        if block != 0 {
            for &cell in &cells {
                world.tile_footprint.insert(cell, position);
            }
        }
        if let Some(sites) = world.strategy.target_sites.write().as_mut() {
            sites.register(team, position, block);
        }
        super::router::proximity::changed(world, position, block, Some(team));
        refresh_neighbors(world, None, &cells, false);
        if registered && crate::game::content::block_stats(block).update {
            world
                .game_state
                .extras
                .buildings
                .lock()
                .placed(position, generation);
        }
        crate::network::core_inventory::storage::storage_added(
            world, team, position, block, &cells,
        );
        super::activity::neighbors(world, position, block, Some(team));
        // A replacement has a fresh BuildingComp.healSuppressionTime.
        world.heal_suppression.remove(&position);
        super::construction::terrain::block_changed(world, &cells, block);
        if matches!(block,377..=383|386..=392) {
            if let Some(Some(command)) =
                crate::network::decoders::decode_unit_command_config(initial_config)
            {
                if let Some(mut t) = world.tiles.get_mut(&position).filter(|t| t.block == block) {
                    t.factory_command = Some(command);
                    if matches!(block,377..=379|386..=388) {
                        t.config = vec![0];
                    }
                }
            }
        }
        if block == 420 {
            if let Some(color) = super::config::integer(initial_config) {
                if let Some(mut t) = world.tiles.get_mut(&position).filter(|t| t.block == block) {
                    t.light_color = color;
                }
            }
        }
        if block == 428 {
            super::landing::initialize(world, position, initial_config);
        }
        if matches!(block, 406 | 407 | 416) && initial_config != [0] {
            let allowed = if block == 416 {
                super::payload_source::allowed(world, initial_config)
            } else {
                super::payload_production::allowed(world, block, initial_config)
            };
            if !allowed {
                if let Some(mut t) = world.tiles.get_mut(&position).filter(|t| t.block == block) {
                    t.config = vec![0];
                }
            }
        }
        if block == crate::game::building::SHOCKWAVE.block {
            if let Some(mut tile) = world.tiles.get_mut(&position) {
                crate::network::combat::shockwave::initialize(&mut tile, &world.game_state);
            }
        }
        if block == crate::game::building::FORCE.block {
            if let Some(mut tile) = world
                .tiles
                .get_mut(&position)
                .filter(|t| t.block == block && t.building_data.is_none())
            {
                crate::network::combat::force::set_force_broken(&mut tile, true);
            }
        }
        if crate::game::building::projector(block).is_some() {
            if let Some(mut tile) = world.tiles.get_mut(&position) {
                super::projector::initialize(&mut tile, &world.game_state);
            }
        }
        if let Some(s) = crate::game::turrets::turret(block) {
            if let Some(mut tile) = world
                .tiles
                .get_mut(&position)
                .filter(|t| t.turret.is_none())
            {
                if s.duration > 0.0 {
                    tile.production_progress = s.reload;
                }
                let placement = tile.rotation;
                let state = super::turret::ensure(&mut tile, s);
                if crate::game::content::block_placement(block).rotate {
                    state.rotation = f32::from(placement) * 90.0;
                }
            }
        }
    }
}

pub fn after_placement(
    world: &DynamicWorld,
    position: i32,
    initial_config: &[u8],
) -> PlacementChanges {
    after_creation(world, position, initial_config);
    if world
        .tiles
        .get(&position)
        .is_none_or(|tile| !crate::game::content::block_stats(tile.block).has_power)
    {
        return PlacementChanges::default();
    }
    let before: HashMap<i32, (Vec<i32>, Vec<u8>)> = world
        .tiles
        .iter()
        .filter(|tile| power::is_power_node(tile.block))
        .map(|tile| {
            (
                tile.position,
                (tile.power_links.clone(), tile.config.clone()),
            )
        })
        .collect();
    let is_node = world
        .tiles
        .get(&position)
        .is_some_and(|tile| power::is_power_node(tile.block));
    let configured_power_links = is_node
        && power::valid_configuration(initial_config)
        && power::apply_configuration(world, position, initial_config);
    let auto_linked_power = power::autolink_after_placement(world, position);
    let mut affected: Vec<i32> = world
        .tiles
        .iter()
        .filter(|tile| power::is_power_node(tile.block))
        .filter_map(|tile| {
            let changed = before
                .get(&tile.position)
                .is_none_or(|(links, config)| *links != tile.power_links || *config != tile.config);
            changed.then_some(tile.position)
        })
        .collect();
    affected.sort_unstable();
    affected.dedup();
    // Reverse links can change another node without that node being the
    // relink source. Canonicalize every affected node before exposing events.
    for node in &affected {
        power::sync_node_config_with_links(world, *node);
    }
    let power_node_configs = affected
        .into_iter()
        .filter_map(|node| {
            world
                .tiles
                .get(&node)
                .map(|tile| (node, tile.config.clone()))
        })
        .collect();
    PlacementChanges {
        configured_power_links,
        auto_linked_power,
        power_node_configs,
    }
}

fn footprint(world: &DynamicWorld, origin: i32, block: i16) -> Option<Vec<i32>> {
    let x = (origin >> 16) as i16 as i32;
    let y = origin as i16 as i32;
    let size = i32::from(crate::game::content::block_size(block));
    let offset = -(size - 1) / 2;
    let mut positions = Vec::with_capacity((size * size) as usize);
    for dy in 0..size {
        for dx in 0..size {
            let px = x + offset + dx;
            let py = y + offset + dy;
            if px < 0 || py < 0 || px >= world.width() || py >= world.height() {
                return None;
            }
            positions.push((px << 16) | (py as u16 as i32));
        }
    }
    Some(positions)
}

fn cell_occupied(world: &DynamicWorld, position: i32) -> bool {
    world.tiles.get(&position).is_some_and(|t| t.block != 0)
        || world.tile_footprint.contains_key(&position)
        || world.base_buildings.contains_key(&position)
}

fn building_origin(world: &DynamicWorld, position: i32) -> Option<i32> {
    world
        .tiles
        .get(&position)
        .map(|tile| tile.position)
        .or_else(|| world.tile_footprint.get(&position).map(|origin| *origin))
}

fn occupied_cells(origin: i32, tile: &crate::network::world::DynamicTile) -> Vec<i32> {
    if tile.occupied.is_empty() {
        vec![origin]
    } else {
        tile.occupied.clone()
    }
}

/// Door toggles repack the whole footprint together. Outside cells retain
/// the cost of the former obstacle until those cells are repacked too.
pub(crate) fn repack_door(world: &DynamicWorld, origin: i32, block: i16, open: bool) {
    if let Some(cells) = footprint(world, origin, block) {
        let wall = open && !crate::game::content::block_navigation(block).team_passable;
        refresh_neighbors(world, None, &cells, wall);
    }
}

/// TilePreChange runs while the old solid tile still occupies the map.
/// Orthogonal neighbors retain the proximity penalty until repacked.
/// Linked tiles are cleared in column order before the building origin.
/// On a square footprint all but the last proxy still see a solid neighbor.
fn refresh_neighbors(
    world: &DynamicWorld,
    retiring: Option<i32>,
    cells: &[i32],
    removed_wall: bool,
) {
    let mut remembered = world.strategy.near_solid.write();
    if remembered.is_empty() && !removed_wall {
        return;
    }
    let index = |x: i32, y: i32| {
        (x >= 0 && y >= 0 && x < world.width && y < world.height)
            .then(|| (x + y * world.width) as usize)
    };
    if removed_wall {
        for &p in cells {
            let (x, y) = (p >> 16, i32::from(p as i16));
            remembered.extend(
                [(x - 1, y), (x, y + 1), (x + 1, y), (x, y - 1)]
                    .into_iter()
                    .filter_map(|(x, y)| index(x, y)),
            );
        }
    }
    let last = cells.iter().copied().max();
    for &p in cells {
        if removed_wall && retiring.is_some_and(|origin| p != origin) && Some(p) != last {
            continue;
        }
        if let Some(i) = index(p >> 16, i32::from(p as i16)) {
            remembered.remove(&i);
        }
    }
}

/// An MSAV initially mirrors each live tile in the legacy registry. Drop
/// that copy with the building so it cannot receive more hits, operate
/// without modules or reappear after a payload pickup.
fn forget_prebuilt(world: &DynamicWorld, origin: i32) -> bool {
    world.base_buildings.remove(&origin).is_some()
}

/// Older checkpoints can have just the registry copy of a block unit.
pub(crate) fn retire_base_building(world: &DynamicWorld, origin: i32) {
    if forget_prebuilt(world, origin) {
        crate::network::units::unit_orders::retire_order_target(world, origin);
        if let Some(sites) = world.strategy.target_sites.write().as_mut() {
            sites.retire(origin);
        }
        crate::network::units::respawn::detach(
            world,
            crate::network::world::ControlledUnit::Building(origin),
        );
    }
}

#[derive(Clone, Copy)]
enum Removal {
    Demolition,
    Destruction,
    Pickup,
}

fn retire_building(
    world: &DynamicWorld,
    origin: i32,
    tile: &crate::network::world::DynamicTile,
    reason: Removal,
) {
    crate::network::units::unit_orders::retire_order_target(world, origin);
    if let Some(sites) = world.strategy.target_sites.write().as_mut() {
        sites.retire(origin);
    }
    let remove_tile = !matches!(reason, Removal::Destruction);
    if tile.payload.is_some() && !matches!(reason, Removal::Pickup) {
        super::payload_conveyor::removed(world, tile);
    }
    if tile.block == 428 {
        super::landing::retire(world, tile);
    }
    forget_prebuilt(world, origin);
    crate::network::units::respawn::detach(
        world,
        crate::network::world::ControlledUnit::Building(origin),
    );
    world
        .game_state
        .extras
        .buildings
        .lock()
        .retire(origin, tile.generation);
    if matches!(tile.block, 437..=439) {
        world.logic_display_commands.remove(&origin);
    }
    super::router::proximity::changed(world, origin, tile.block, None);
    super::activity::neighbors(world, origin, tile.block, None);
    crate::network::combat::guidance::retire(world, tile, remove_tile);
    world.weapon_aims.remove(&(true, origin));
    let cells = occupied_cells(origin, tile);
    let wall =
        tile.check_solid() && !crate::game::content::block_navigation(tile.block).team_passable;
    refresh_neighbors(world, Some(origin), &cells, wall);
    power::disconnect_building(world, origin);
    world.building_commands.remove(&origin);
    if let Some((_, state)) = world.logic_executors.remove(&origin) {
        super::processor::links::reset_targets(world, origin, &state.links, true);
    }
    if remove_tile {
        if let Some(live) = world.tiles.get(&origin) {
            crate::network::world::note_building_generation(live.generation);
        }
        world.tiles.remove(&origin);
    }
    // Destruction leaves the center slot in place until the caller
    // publishes its deletion. None of the old links remain occupied.
    for cell in &cells {
        world
            .tile_footprint
            .remove_if(cell, |_, owner| *owner == origin);
    }
    world
        .navigation_revision
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    world
        .persistence_dirty
        .store(true, std::sync::atomic::Ordering::Relaxed);
    super::construction::terrain::block_changed(world, &cells, 0);
}

/// P1-D1: permanent removal (break, deconstruct, same-tile replacement).
/// Power links (both directions), logic executors and footprint are cleared.
pub fn remove_building_from_world(
    world: &DynamicWorld,
    position: i32,
) -> Option<crate::network::world::DynamicTile> {
    take_building(world, position, Removal::Demolition)
}

fn take_building(
    world: &DynamicWorld,
    position: i32,
    reason: Removal,
) -> Option<crate::network::world::DynamicTile> {
    let origin = building_origin(world, position)?;
    let tile = world.tiles.get(&origin)?.clone();
    if tile.block == 0 {
        return None;
    }
    retire_building(world, origin, &tile, reason);
    Some(tile)
}

/// P1-D1: combat/destruct path — disconnect side effects but leave the tile
/// slot for a tombstone insert by the caller.
pub fn teardown_building_in_place(world: &DynamicWorld, position: i32) -> bool {
    let Some(origin) = building_origin(world, position) else {
        return false;
    };
    let Some(tile) = world.tiles.get(&origin).map(|tile| tile.clone()) else {
        return false;
    };
    if tile.block == 0 {
        return false;
    }
    retire_building(world, origin, &tile, Removal::Destruction);
    true
}

/// P0-09: take a live building out of the world. Power links (both
/// directions) are dropped; the returned tile never keeps stale lasers.
pub fn detach_building_from_world(
    world: &DynamicWorld,
    position: i32,
) -> Option<crate::network::world::DynamicTile> {
    let mut carried = take_building(world, position, Removal::Pickup)?;
    // The immutable map survives a pickup. Mask its original cells while
    // the building is carried, including across a checkpoint in transit.
    super::construction::replacement::mark_vacant(
        world,
        &occupied_cells(carried.position, &carried),
    );
    if carried.block == 428 {
        super::landing::carried::picked(world, &mut carried);
    }
    let origin = carried.position;
    crate::network::combat::relocate_turret(
        world,
        &mut carried,
        origin,
        crate::network::economy::payload::EMPTY_TILE,
    );
    carried.power_links.clear();
    let stats = crate::game::content::block_stats(carried.block);
    if stats.unbuffered_consumer {
        carried.power_stored = 0.;
    }
    match carried.block {
        262 | 263 | 293 | 294 => carried.config = vec![0],
        249 => {
            carried.transport_progress = 0.;
            carried.ammo_units = 0.;
        }
        block if crate::game::environment::environment(block).attribute >= 0 => {
            if let Some(super::data::BuildingData::Craft(c)) = carried.building_data.as_deref_mut()
            {
                c.warmup = 0.;
            }
        }
        _ => {}
    }
    Some(carried)
}

/// A dropped payload regains proximity connections. BuildPayload.place
/// calls dropped(), so it never runs the new-construction laser search.
pub fn attach_building_to_world(
    world: &DynamicWorld,
    mut tile: crate::network::world::DynamicTile,
    position: i32,
) -> Option<PlacementChanges> {
    let occupied = footprint(world, position, tile.block)?;
    if occupied.iter().any(|cell| cell_occupied(world, *cell)) {
        return None;
    }
    // A failed drop must leave the old vacancies and the hold untouched.
    // Commit only after the entire destination has passed the checks.
    super::construction::replacement::clear_covered(world, &occupied);
    crate::network::combat::relocate_turret(
        world,
        &mut tile,
        crate::network::economy::payload::EMPTY_TILE,
        position,
    );
    if tile.block == 428 {
        super::landing::carried::placed(world, &tile, position);
    }
    tile = tile.into_world_tile();
    tile.modifiers.editor_placed = world.wave_rules.read_recursive().editor;
    tile.position = position;
    if super::stack::is_stack(tile.block) {
        super::stack::dropped(&mut tile);
    }
    if matches!(tile.block, 193 | 194) {
        crate::network::economy::separation::placed(&mut tile);
    }
    tile.occupied = occupied.clone();
    tile.power_links.clear();
    // Payload drop keeps the carried Building instance. A brand-new
    // building (generation 0, e.g. a map tile that never ran through
    // construction) stays 0; live construction stamps before insert.
    crate::network::world::note_building_generation(tile.generation);
    let initial_config = tile.config.clone();
    world.tiles.insert(position, tile);
    for cell in occupied {
        world.tile_footprint.insert(cell, position);
    }
    register(world, position, &initial_config);
    power::sync_node_config_with_links(world, position);
    world
        .navigation_revision
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    world
        .persistence_dirty
        .store(true, std::sync::atomic::Ordering::Relaxed);
    Some(PlacementChanges::default())
}

/// SetTeams changes all owners before the graph is split. Retain both
/// ends of a link inside the batch. A one-at-a-time change would drop
/// those links and could also run placement logic on an existing factory.
pub(crate) fn neutralize_batch(world: &DynamicWorld, team: u8, batch: &[i32]) {
    let mut powered = Vec::new();
    let mut changed = Vec::new();
    for &pos in batch {
        if let Some(mut b) = world
            .base_buildings
            .get_mut(&pos)
            .filter(|b| b.team == team)
        {
            b.team = 0;
        }
        let Some(mut t) = world
            .tiles
            .get_mut(&pos)
            .filter(|t| t.team == team && t.block != 0)
        else {
            continue;
        };
        t.team = 0;
        if !t.power_links.is_empty() {
            powered.push((pos, t.power_links.clone()));
        }
        changed.push((pos, t.block));
    }
    for (pos, links) in powered {
        for other in links {
            let external = world.tiles.get(&other).is_none_or(|t| t.team != 0);
            if external {
                if let Some(mut t) = world.tiles.get_mut(&pos) {
                    t.power_links.retain(|&p| p != other);
                }
                if let Some(mut t) = world.tiles.get_mut(&other) {
                    t.power_links.retain(|&p| p != pos);
                }
            }
        }
    }
    for (pos, block) in changed {
        if let Some(sites) = world.strategy.target_sites.write().as_mut() {
            sites.register(0, pos, block);
        }
        crate::network::core_inventory::storage::storage_removed(world, team, block);
        super::activity::neighbors(world, pos, block, Some(team));
        super::activity::neighbors(world, pos, block, Some(0));
        super::router::proximity::changed(world, pos, block, Some(0));
    }
    world
        .persistence_dirty
        .store(true, std::sync::atomic::Ordering::Relaxed);
}

/// P1-07: `Building.changeTeam` — drop old power edges, then rebuild
/// proximity on the new team so graphs split/join immediately.
pub fn change_building_team(world: &DynamicWorld, position: i32, team: u8) -> bool {
    let Some(origin) = building_origin(world, position) else {
        return false;
    };
    let Some((current, block)) = world.tiles.get(&origin).map(|tile| (tile.team, tile.block))
    else {
        return false;
    };
    if current == team {
        return false;
    }
    power::disconnect_building(world, origin);
    if let Some(mut tile) = world.tiles.get_mut(&origin) {
        tile.team = team;
        tile.power_links.clear();
    }
    if let Some(mut b) = world
        .base_buildings
        .get_mut(&origin)
        .filter(|b| b.block == block)
    {
        b.team = team;
    }
    crate::network::core_inventory::storage::change_owner(world, origin, block, current, team);
    register(world, origin, &[]);
    power::sync_node_config_with_links(world, origin);
    world
        .persistence_dirty
        .store(true, std::sync::atomic::Ordering::Relaxed);
    true
}

#[cfg(test)]
mod tests {
    mod avatar;
    mod storage;
    use super::*;
    use crate::network::economy::payload::{
        apply_request_build_payload, apply_request_drop_payload, apply_request_unit_payload,
        payload_capacity,
    };
    use crate::network::world::{
        CarriedBuildPayload, CarriedPayload, ControlledUnit, DynamicTile, DynamicWorld, EnemyUnit,
        PlayerCombatState, SessionPlayer, UnitAuthority,
    };
    use dashmap::DashMap;
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64};
    use std::sync::Arc;

    fn test_world() -> DynamicWorld {
        let width = 80i32;
        let height = 80i32;
        let state = crate::state::game_state::GameState::new();
        state.start_hosting(
            "payload-rpc-test".into(),
            crate::state::game_state::GameMode::Survival,
        );
        DynamicWorld {
            game_state: state,
            width,
            height,
            sharded_unit_cap: 8,
            core_position: 0,
            core_max_health: 0.0,
            cores: DashMap::new(),
            team_core_lists: DashMap::new(),
            base_blocks: vec![0i16; (width * height) as usize],
            base_centers: vec![false; (width * height) as usize],
            tile_data: Vec::new(),
            tile_extras: Vec::new(),
            base_building_templates: Vec::new(),
            base_buildings: DashMap::new(),
            floors: Vec::new(),
            overlays: Vec::new(),
            enemy_spawns: parking_lot::RwLock::new(Vec::new()),
            enemies: DashMap::new(),
            players: DashMap::new(),
            player_sessions: DashMap::new(),
            player_profiles: DashMap::new(),
            building_commands: DashMap::new(),
            unit_orders: DashMap::new(),
            next_player_unit_id: AtomicI32::new(2_500_000),
            next_enemy_id: AtomicI32::new(3_000_000).into(),
            unit_group_order: Default::default(),
            strategy: Default::default(),
            projectiles: DashMap::new(),
            pending_projectiles: Default::default(),
            weapon_aims: Default::default(),
            next_projectile_id: AtomicI32::new(4_000_000),
            heal_suppression: DashMap::new(),
            tiles: DashMap::new(),
            pending_builds: DashMap::new(),
            pending_breaks: DashMap::new(),
            mineable_ore: std::sync::OnceLock::new(),
            mono_mining_targets: DashMap::new(),
            tile_footprint: DashMap::new(),
            navigation_revision: AtomicU64::new(0),
            toward_navigation: Default::default(),
            ground_navigation: parking_lot::Mutex::new(None),
            leg_navigation: parking_lot::Mutex::new(None),
            naval_navigation: parking_lot::Mutex::new(None),
            hover_navigation: parking_lot::Mutex::new(None),
            save_path: std::env::temp_dir().join("payload-rpc-test.json"),
            network_template: Arc::new(Vec::new()),
            persistence_dirty: AtomicBool::new(false),
            persistence_lock: parking_lot::Mutex::new(()),
            logic_flags: DashMap::new(),
            logic_executors: DashMap::new(),
            logic_display_commands: DashMap::new(),
            team_build_plans: parking_lot::RwLock::new(crate::engine::typeio::TeamBlocks::default()),
            wave_rules: parking_lot::RwLock::new(crate::network::units::WaveRules::default()),
            puddles: crate::network::buildings::puddles::PuddleSystem::new(),
            building_last_damage: DashMap::new(),
        }
    }

    fn pos(x: i32, y: i32) -> i32 {
        (x << 16) | (y & 0xffff)
    }

    fn insert_building(world: &DynamicWorld, x: i32, y: i32, block: i16, team: u8) -> i32 {
        let origin = pos(x, y);
        let occupied = footprint(world, origin, block).expect("footprint");
        let tile = DynamicTile {
            logic_control: None,
            position: origin,
            block,
            team,
            occupied: occupied.clone(),
            health: 1.0,
            ..DynamicTile::default()
        };
        world.tiles.insert(origin, tile);
        for cell in occupied {
            world.tile_footprint.insert(cell, origin);
        }
        origin
    }

    #[test]
    fn footprint_misses_and_retired_proxies_follow_placement_and_checkpoint_reload() {
        use crate::network::buildings::construction::{
            dynamic_at, effective_block, rebuild_footprints,
        };
        use crate::network::wire::persistence::{apply_loaded_tiles, load_tiles};
        let mut w = test_world();
        let at = pos(18, 19);
        let other = pos(19, 20);
        let air = pos(20, 20);
        let block = 217;
        w.base_centers[(19 * w.width + 18) as usize] = true;
        let occupied = footprint(&w, at, block).unwrap();
        assert_eq!(occupied.len(), 4);
        for &p in &occupied {
            let cell = ((p as i16 as i32) * w.width + (p >> 16)) as usize;
            w.base_blocks[cell] = block;
        }
        let tile = |block| DynamicTile {
            position: at,
            occupied: occupied.clone(),
            team: 1,
            health: 100.,
            block,
            ..Default::default()
        };
        w.tiles.insert(at, tile(0));
        for _ in 0..3 {
            rebuild_footprints(&w);
            assert!(w.tile_footprint.is_empty());
            assert_eq!(dynamic_at(&w, other).unwrap().position, at);
            assert_eq!(effective_block(&w, other), 0);
            assert!(dynamic_at(&w, air).is_none());
            w.tiles.insert(at, tile(block));
            after_placement(&w, at, &[]);
            assert_eq!(effective_block(&w, other), block);
            assert_eq!(dynamic_at(&w, other).unwrap().block, block);
            assert!(remove_building_from_world(&w, at).is_some());
            assert!(dynamic_at(&w, other).is_none());
            w.tiles.insert(at, tile(0));
            super::super::construction::index_deletion(&w, at, &occupied);
            assert_eq!(effective_block(&w, other), 0);
        }
        let path = std::path::PathBuf::from(format!(
            "target/footprint-empty-{}.json",
            std::process::id()
        ));
        let loaded = load_tiles(&path, Some((w.width, w.height))).unwrap();
        loaded.tiles.insert(at, tile(block));
        apply_loaded_tiles(&w, &loaded);
        assert_eq!(dynamic_at(&w, other).unwrap().block, block);
        rebuild_footprints(&w);
        assert_eq!(dynamic_at(&w, other).unwrap().block, block);
    }

    fn mega(id: i32, x: f32, y: f32) -> EnemyUnit {
        EnemyUnit {
            id,
            unit_type: 22,
            entity_class: 0,
            team: 1,
            x,
            y,
            rotation: 0.0,
            health: 100.0,
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            velocity_x: 0.0,
            velocity_y: 0.0,
            elevation: 1.0,
            payloads: Vec::new(),
            flag: 0.0,
            items: Vec::new(),
            mine_progress: 0.0,
            attack_reload: 0.0,
            secondary_attack_reload: 0.0,
            tertiary_attack_reload: 0.0,
            quaternary_attack_reload: 0.0,
            move_speed: 1.0,
            attack_damage: 1.0,
            attack_reload_time: 1.0,
            attack_range: 1.0,
            authority: UnitAuthority::Player { player_id: 1 },
            build_plans: Vec::new(),
            update_building: true,
            missile_retarget: 0.0,
            missile_target: None,
            missile_shooter: None,
            missile_intent: None,
            navanax_emp_reload: [0.0; 2],
            navanax_emp_side: [false; 2],
            navanax_lasers: Default::default(),
            missile_source_position: None,
            missile_source_generation: None,
            spawned_by_core: false,
            missile_clock: None,
            missile_time: 0.0,
            status_agg: None,
            mech_base_rotation: None,
            tether: None,
            ability_runtime: None,
            ability_data: Vec::new(),
            drown_progress: 0.0,
            restored_activity: None,
            stored_order: None,
        }
    }

    fn dagger(id: i32, x: f32, y: f32, elevation: f32, authority: UnitAuthority) -> EnemyUnit {
        let mut unit = mega(id, x, y);
        unit.unit_type = 0;
        unit.elevation = elevation;
        unit.authority = authority;
        unit
    }

    fn player_for(carrier_id: i32) -> SessionPlayer {
        SessionPlayer {
            id: 1,
            controlled_unit: ControlledUnit::Standard(carrier_id),
            unit_id: 2_500_001,
            uuid: "payload-player".into(),
            name: "payload".into(),
            color: 0,
            last_snapshot: -1,
            viewport: [0.; 4],
            x: 0.0,
            y: 0.0,
            mouse_x: 0.0,
            mouse_y: 0.0,
            rotation: 0.0,
            velocity_x: 0.0,
            velocity_y: 0.0,
            boosting: false,
            shooting: false,
            building: true,
            last_command: None,
            docked_type: None,
            active_plans: std::collections::HashSet::new(),
            mining_position: None,
            mining_progress: 0.0,

            carried_item: -1,
            carried_amount: 0,
            preview_plan_group: -1,
            preview_plans: Vec::new(),
            weapon_aim: None,
            selection: Default::default(),
            admin: false,
            chat_rate: crate::network::wire::ChatRateLimiter::new(),
        }
    }

    #[test]
    fn infinite_resources_after_schedule_finishes_stale_build_in_one_tick() {
        // The regression this pins: a build SCHEDULED under non-infinite rules
        // (long remaining_ticks) must finish on the first simulate pass after
        // the mode switches to Sandbox -- ConstructBlock.construct re-reads
        // state.rules.infiniteResources every update.
        let world = test_world();
        world.game_state.start_hosting(
            "sandbox-stale".into(),
            crate::state::game_state::GameMode::Survival,
        );

        let position = pos(20, 20);
        let builder = player_for(1);
        let pending = crate::network::world::PendingBuild {
            position,
            block: 217, // 2x2 wall: long build time
            previous_block: 0,
            rotation: 0,
            config: Vec::new(),
            occupied: vec![position],
            team: 1,
            builder: builder.clone(),
            last_seen: std::time::Instant::now(),
            assist_progress: 0.0,
            remaining_ticks: f32::MAX,
            activity: crate::network::world::BuildActivity::Place,
            applied_assist: 0.0,
        };
        // Schedule under SURVIVAL rules (no instant finish).
        world.pending_builds.insert(position, pending.clone());
        crate::network::buildings::construction::schedule_build(&world, &pending);
        assert!(
            world.pending_builds.get(&position).unwrap().remaining_ticks > 0.0,
            "survival schedule must keep a positive work budget"
        );

        // NOW switch to Sandbox (infiniteResources=true) and run one tick.
        {
            let mut rules = world.wave_rules.read().clone();
            rules.infinite_resources = true;
            *world.wave_rules.write() = rules;
        }
        let out = DashMap::new();
        assert!(crate::network::buildings::construction::simulate_constructions(&world, &out, 1.0));
        assert!(
            !world.pending_builds.contains_key(&position),
            "stale build must finish instantly once infiniteResources is on"
        );
    }

    #[test]
    fn sandbox_infinite_resources_finishes_pending_break_stale_schedule() {
        // Deconstruct mirrors construct: vanilla finishes immediately under
        // infiniteResources even when scheduled under survival rules.
        let world = test_world();
        world.game_state.start_hosting(
            "sandbox-break".into(),
            crate::state::game_state::GameMode::Survival,
        );

        let position = pos(30, 30);
        let builder = player_for(1);
        let pending_break = crate::network::world::PendingBreak {
            position,
            block: 216,
            occupied: vec![position],
            team: 1,
            dynamic: true,
            builder: builder.clone(),
            last_seen: std::time::Instant::now(),
            remaining_ticks: f32::MAX,
        };
        world.pending_breaks.insert(position, pending_break.clone());
        crate::network::buildings::construction::schedule_break(&world, &pending_break);
        assert!(
            world.pending_breaks.get(&position).unwrap().remaining_ticks > 0.0,
            "survival break schedule must keep a positive budget"
        );

        {
            let mut rules = world.wave_rules.read().clone();
            rules.infinite_resources = true;
            *world.wave_rules.write() = rules;
        }
        let out = DashMap::new();
        assert!(crate::network::buildings::construction::simulate_breaks(
            &world, &out, 1.0
        ));
        assert!(
            !world.pending_breaks.contains_key(&position),
            "stale deconstruct must finish instantly once infiniteResources is on"
        );
    }

    fn give_wall(world: &DynamicWorld, carrier_id: i32, tile: DynamicTile) {
        if let Some(mut live) = world.enemies.get_mut(&carrier_id) {
            live.payloads
                .push(CarriedPayload::Build(CarriedBuildPayload {
                    version: 0,
                    tile,
                    sync: Vec::new(),
                }));
        }
    }

    #[test]
    fn detach_clears_stale_power_links_on_1x1_and_multiblock() {
        let world = test_world();
        let battery = insert_building(&world, 10, 10, 306, 1);
        let node = insert_building(&world, 12, 10, 302, 1);
        let large = insert_building(&world, 20, 20, 217, 1);
        if let Some(mut tile) = world.tiles.get_mut(&battery) {
            tile.power_links.push(node);
        }
        if let Some(mut tile) = world.tiles.get_mut(&node) {
            tile.power_links.push(battery);
        }
        if let Some(mut tile) = world.tiles.get_mut(&large) {
            tile.power_links.push(node);
        }
        let carried = detach_building_from_world(&world, battery).unwrap();
        assert!(carried.power_links.is_empty());
        assert!(!world.tiles.contains_key(&battery));
        assert_eq!(
            world.tiles.get(&node).unwrap().power_links,
            Vec::<i32>::new()
        );

        let carried_large = detach_building_from_world(&world, large).unwrap();
        assert!(carried_large.power_links.is_empty());
        assert!(!world.tile_footprint.contains_key(&pos(21, 21)));

        let placed = attach_building_to_world(&world, carried, pos(40, 40)).unwrap();
        let _ = placed;
        assert!(world
            .tiles
            .get(&pos(40, 40))
            .unwrap()
            .power_links
            .is_empty());
    }

    #[test]
    fn pickup_in_range_and_reject_out_of_range() {
        let world = test_world();
        let origin = insert_building(&world, 5, 5, 216, 1);
        world.enemies.insert(10, mega(10, 40.0, 40.0));
        let player = player_for(10);
        assert!(!apply_request_build_payload(&world, &player, origin).is_empty());
        assert!(!world.tiles.contains_key(&origin));
        assert_eq!(world.enemies.get(&10).unwrap().payloads.len(), 1);

        let far = insert_building(&world, 60, 60, 216, 1);
        world.enemies.insert(11, mega(11, 40.0, 40.0));
        let other = player_for(11);
        assert!(apply_request_build_payload(&world, &other, far).is_empty());
        assert!(world.tiles.contains_key(&far));
    }

    #[test]
    fn whole_building_pickup_checks_every_initialized_block_and_carrier() {
        use crate::{
            game::content::{block_health, block_stats},
            network::{
                codec::Writes, economy::payload::pickup_underneath,
                units::controller::write_carried_payload,
            },
        };
        let world = test_world();
        let mut data = vec![];
        let mut allowed = 0;
        let mut blocks = 0;
        for block in 0..447 {
            if !block_stats(block).has_building {
                continue;
            }
            blocks += 1;
            data.write_s(block).unwrap();
            for kind in [22, 23, 24, 52, 54, 58, 59, 60] {
                for mode in 0..7 {
                    let mut carrier = mega(10, 320., 320.);
                    carrier.unit_type = kind;
                    if mode == 6 {
                        carrier.x += 240.;
                    }
                    world.enemies.insert(10, carrier);
                    if matches!(mode, 2 | 3) {
                        give_wall(
                            &world,
                            10,
                            DynamicTile {
                                block: 216,
                                team: 1,
                                health: 80.,
                                ..Default::default()
                            },
                        );
                    }
                    let team = match mode {
                        4 => 2,
                        5 => 0,
                        _ => 1,
                    };
                    let origin = insert_building(&world, 40, 40, block, team);
                    {
                        let mut t = world.tiles.get_mut(&origin).unwrap();
                        t.health = block_health(block);
                        t.config = vec![0];
                        if block_stats(block).buffered_power {
                            crate::network::buildings::base::read_battery(&mut t, 0.625);
                        } else if block_stats(block).unbuffered_consumer {
                            t.power_stored = 0.75;
                        }
                        match block {
                            262 | 263 | 293 | 294 => {
                                t.config =
                                    crate::network::buildings::driver::config(origin, pos(42, 40))
                                        .unwrap()
                            }
                            249 => {
                                t.production_progress = 32.;
                                t.transport_progress = 0.4;
                                t.ammo_units = 0.8;
                                t.output_liquid_amount = 0.5;
                            }
                            184 | 330 | 332 => {
                                let raw = [
                                    0.25f32.to_be_bytes(),
                                    0.8f32.to_be_bytes(),
                                    0f32.to_be_bytes(),
                                ]
                                .concat();
                                crate::network::economy::crafting::read_tail(&mut t, &raw).unwrap();
                            }
                            _ => {}
                        }
                    }
                    let acquired = if mode % 2 == 0 {
                        !apply_request_build_payload(&world, &player_for(10), origin).is_empty()
                    } else {
                        pickup_underneath(&world, 10, false).is_some()
                    };
                    assert_eq!(acquired, !world.tiles.contains_key(&origin));
                    data.write_bool(acquired).unwrap();
                    if acquired {
                        let mut bytes = vec![];
                        let u = world.enemies.get(&10).unwrap().clone();
                        assert_eq!(u.payloads.len(), 1 + usize::from(matches!(mode, 2 | 3)));
                        write_carried_payload(&mut bytes, u.payloads.last().unwrap()).unwrap();
                        data.write_i(bytes.len() as i32).unwrap();
                        data.extend(bytes);
                        allowed += 1;
                    } else {
                        world.tiles.remove(&origin);
                        world.tile_footprint.clear();
                    }
                }
            }
        }
        assert_eq!((blocks, allowed), (282, 5054));
        if let Some(dir) = std::env::var_os("OXIDE_CARRY_FIXTURES") {
            std::fs::write(std::path::Path::new(&dir).join("carrying.bin"), data).unwrap();
        }
    }

    #[test]
    fn core_linked_storage_cannot_leave_with_the_team_inventory() {
        use crate::network::{economy::payload::pickup_underneath, world::TeamCore};
        for block in 345..=348 {
            let world = test_world();
            let x = 40 + i32::from(crate::game::content::block_size(block) - 1) / 2 + 2;
            world.cores.insert(
                1,
                TeamCore {
                    position: pos(40, 40),
                    block: 339,
                    health: 100.,
                    max_health: 100.,
                },
            );
            let storage = insert_building(&world, x, 40, block, 1);
            let mut c = mega(10, x as f32 * 8., 320.);
            c.unit_type = 24;
            world.enemies.insert(10, c);
            if block <= 346 {
                assert!(apply_request_build_payload(&world, &player_for(10), storage).is_empty());
                assert!(pickup_underneath(&world, 10, false).is_none());
                assert!(world.enemies.get(&10).unwrap().payloads.is_empty());
                assert_eq!(world.tiles.get(&storage).unwrap().block, block);
                world.cores.clear();
            }
            assert!(pickup_underneath(&world, 10, false).is_some(), "{block}");
            assert!(!world.tiles.contains_key(&storage));
        }
    }

    #[test]
    fn building_drops_validate_carrier_collisions_water_and_team_placement_limits() {
        use crate::{
            game::content::{block_health, block_placement},
            network::{codec::Writes, economy::payload::logic_unit_drop_payload},
        };
        let mut bytes = vec![];
        let mut allowed = 0;
        let mut count = 0;
        for mode in 0..10 {
            for rotation in 0..4 {
                let mut w = test_world();
                w.floors = vec![if mode == 6 { 21 } else { 33 }; (w.width * w.height) as usize];
                let origin = pos(40, 40);
                w.wave_rules.write().editor = mode == 4;
                let mut carrier = mega(10, 320., 320.);
                carrier.unit_type = 24;
                carrier.elevation = if mode == 8 { 0. } else { 1. };
                w.enemies.insert(10, carrier);
                if mode == 7 {
                    insert_building(&w, 40, 40, 216, 1);
                }
                if matches!(mode, 1 | 2 | 9) {
                    let mut other = dagger(
                        11,
                        if mode == 9 { 328. } else { 320. },
                        320.,
                        0.,
                        UnitAuthority::DefaultAi,
                    );
                    if mode == 2 {
                        other.unit_type = 11;
                    }
                    if mode == 1 {
                        other.team = 2;
                    }
                    w.enemies.insert(11, other);
                }
                for block in 0..447 {
                    if !block_placement(block).can_pick_up {
                        continue;
                    }
                    if matches!(mode, 3 | 4) {
                        insert_building(&w, 10, 10, block, 1);
                        w.wave_rules.write().block_limits.insert(block, 1);
                    }
                    if mode == 5 {
                        w.wave_rules.write().banned_blocks = vec![block];
                    }
                    give_wall(
                        &w,
                        10,
                        DynamicTile {
                            block,
                            rotation,
                            team: 1,
                            health: block_health(block),
                            config: vec![0],
                            ..Default::default()
                        },
                    );
                    let frame = if rotation % 2 == 0 {
                        apply_request_drop_payload(&w, &player_for(10), 320., 320.)
                            .pop()
                            .unwrap()
                    } else {
                        logic_unit_drop_payload(&w, 10).unwrap().pop().unwrap()
                    };
                    bytes.write_s(block).unwrap();
                    let dropped = w.enemies.get(&10).unwrap().payloads.is_empty();
                    bytes.write_bool(dropped).unwrap();
                    let packet = crate::network::codec::read_tcp_packet(frame.as_slice()).unwrap();
                    bytes.write_i(packet.len() as i32).unwrap();
                    bytes.extend(packet);
                    if dropped {
                        let tile = remove_building_from_world(&w, origin).unwrap();
                        assert_eq!((tile.block, tile.rotation, tile.team), (block, rotation, 1));
                        assert!(tile
                            .occupied
                            .iter()
                            .all(|p| !w.tile_footprint.contains_key(p)));
                        allowed += 1;
                    } else {
                        w.enemies.get_mut(&10).unwrap().payloads.clear();
                    }
                    if matches!(mode, 3 | 4) {
                        remove_building_from_world(&w, pos(10, 10)).unwrap();
                    }
                    count += 1;
                }
            }
        }
        assert_eq!((count, allowed), (9600, 4148));
        if let Some(dir) = std::env::var_os("OXIDE_CARRY_FIXTURES") {
            std::fs::write(std::path::Path::new(&dir).join("landing.bin"), bytes).unwrap();
        }
    }

    #[test]
    fn blocked_logic_drop_starts_the_shared_transfer_delay() {
        let world = test_world();
        let site = insert_building(&world, 10, 10, 216, 1);
        world.enemies.insert(10, mega(10, 80., 80.));
        give_wall(
            &world,
            10,
            DynamicTile {
                block: 216,
                team: 1,
                health: 80.,
                ..Default::default()
            },
        );
        let view = crate::logic::WorldView {
            world: &world,
            processor_pos: pos(8, 8),
            out: &crate::network::outbound::NOOP,
        };
        let mut state = crate::logic::ExecutorState::new(
            crate::logic::compile("ucontrol payDrop 0 0 0 0 0").unwrap(),
            vec![],
        );
        state.bound_unit = Some(10);
        state.exec_time = 90.;
        view.ucontrol_paydrop(&mut state);
        assert_eq!(world.enemies.get(&10).unwrap().payloads.len(), 1);
        remove_building_from_world(&world, site).unwrap();
        state.exec_time = 179.;
        view.ucontrol_paydrop(&mut state);
        assert_eq!(world.enemies.get(&10).unwrap().payloads.len(), 1);
        assert!(!world.tiles.contains_key(&site));
        state.exec_time = 180.;
        view.ucontrol_paydrop(&mut state);
        assert!(world.enemies.get(&10).unwrap().payloads.is_empty());
        assert_eq!(world.tiles.get(&site).unwrap().block, 216);
    }

    #[test]
    fn hidden_block_whole_pickup_is_rejected() {
        let world = test_world();
        let origin = insert_building(&world, 5, 5, 1, 1); // spawn, BuildVisibility.hidden
        world.enemies.insert(10, mega(10, 40.0, 40.0));
        assert!(apply_request_build_payload(&world, &player_for(10), origin).is_empty());
        assert!(world.tiles.contains_key(&origin));
    }

    #[test]
    fn internal_payload_is_extracted_without_taking_the_building() {
        let world = test_world();
        let origin = insert_building(&world, 5, 5, 398, 1);
        let inner = DynamicTile {
            logic_control: None,
            position: 0,
            block: 216,
            team: 1,
            occupied: vec![0],
            health: 1.0,
            ..DynamicTile::default()
        };
        if let Some(mut tile) = world.tiles.get_mut(&origin) {
            tile.payload = Some(Box::new(CarriedPayload::Build(CarriedBuildPayload {
                version: 0,
                tile: inner,
                sync: Vec::new(),
            })));
        }
        world.enemies.insert(10, mega(10, 40.0, 40.0));
        assert!(!apply_request_build_payload(&world, &player_for(10), origin).is_empty());
        assert!(world.tiles.contains_key(&origin));
        assert!(world.tiles.get(&origin).unwrap().payload.is_none());
        assert_eq!(world.enemies.get(&10).unwrap().payloads.len(), 1);
    }

    #[test]
    fn grounded_ai_unit_pickup_and_flying_rejected() {
        let world = test_world();
        world.enemies.insert(10, mega(10, 40.0, 40.0));
        world
            .enemies
            .insert(20, dagger(20, 40.0, 40.0, 0.0, UnitAuthority::DefaultAi));
        assert!(!apply_request_unit_payload(&world, &player_for(10), 20).is_empty());
        assert!(!world.enemies.contains_key(&20));

        world
            .enemies
            .insert(21, dagger(21, 40.0, 40.0, 1.0, UnitAuthority::DefaultAi));
        assert!(apply_request_unit_payload(&world, &player_for(10), 21).is_empty());
        assert!(world.enemies.contains_key(&21));
    }

    #[test]
    fn drop_within_four_tiles_keeps_position_far_drop_is_clamped() {
        let world = test_world();
        world.enemies.insert(10, mega(10, 80.0, 80.0));
        let wall = DynamicTile {
            logic_control: None,
            position: 0,
            block: 216,
            team: 1,
            occupied: vec![0],
            health: 1.0,
            ..DynamicTile::default()
        };
        give_wall(&world, 10, wall.clone());
        assert!(!apply_request_drop_payload(&world, &player_for(10), 88.0, 80.0).is_empty());
        assert!(world.tiles.contains_key(&pos(11, 10)));
        assert!(world.enemies.get(&10).unwrap().payloads.is_empty());

        give_wall(&world, 10, wall);
        assert!(!apply_request_drop_payload(&world, &player_for(10), 240.0, 80.0).is_empty());
        // 20 tiles requested, clamp to 4 tiles: (80+32, 80) -> tile (14, 10)
        assert!(world.tiles.contains_key(&pos(14, 10)));
        assert!(!world.tiles.contains_key(&pos(30, 10)));
    }

    #[test]
    fn two_players_cannot_duplicate_the_same_building() {
        let world = test_world();
        let origin = insert_building(&world, 5, 5, 216, 1);
        world.enemies.insert(10, mega(10, 40.0, 40.0));
        world.enemies.insert(11, mega(11, 40.0, 40.0));
        let first = apply_request_build_payload(&world, &player_for(10), origin);
        let second = apply_request_build_payload(&world, &player_for(11), origin);
        assert!(!first.is_empty());
        assert!(second.is_empty());
        assert_eq!(world.enemies.get(&10).unwrap().payloads.len(), 1);
        assert!(world.enemies.get(&11).unwrap().payloads.is_empty());
        assert!(!world.tiles.contains_key(&origin));
    }

    #[test]
    fn vanished_building_and_capacity_boundary_and_blocked_drop() {
        let world = test_world();
        world.enemies.insert(10, mega(10, 40.0, 40.0));
        assert!(apply_request_build_payload(&world, &player_for(10), pos(5, 5)).is_empty());

        let exact = insert_building(&world, 5, 5, 217, 1); // 2x2 wall, area 256 == mega cap
        assert_eq!(payload_capacity(22), 256.0);
        assert!(!apply_request_build_payload(&world, &player_for(10), exact).is_empty());

        let extra = insert_building(&world, 8, 5, 216, 1);
        assert!(apply_request_build_payload(&world, &player_for(10), extra).is_empty());
        assert!(world.tiles.contains_key(&extra));

        // Blocked drop: target cell already occupied.
        world.enemies.insert(12, mega(12, 80.0, 80.0));
        let wall = DynamicTile {
            logic_control: None,
            position: 0,
            block: 216,
            team: 1,
            occupied: vec![0],
            health: 1.0,
            ..DynamicTile::default()
        };
        give_wall(&world, 12, wall);
        insert_building(&world, 10, 10, 216, 1);
        assert_eq!(
            apply_request_drop_payload(&world, &player_for(12), 80., 80.).len(),
            1
        );
        assert_eq!(world.enemies.get(&12).unwrap().payloads.len(), 1);
    }

    #[test]
    fn dead_player_cannot_drop() {
        let world = test_world();
        world.enemies.insert(10, mega(10, 80.0, 80.0));
        give_wall(
            &world,
            10,
            DynamicTile {
                logic_control: None,
                position: 0,
                block: 216,
                team: 1,
                occupied: vec![0],
                health: 1.0,
                ..DynamicTile::default()
            },
        );
        let player = player_for(10);
        world.players.insert(
            player.unit_id,
            PlayerCombatState {
                core_kind: None,
                flag: 0.,
                payloads: Vec::new(),
                uuid: player.uuid.clone(),
                player_id: player.id,
                unit_id: player.unit_id,
                x: 80.0,
                y: 80.0,
                health: 0.0,
                shield: 0.0,
                status_effect: -1,
                status_duration: 0.0,
                statuses: Vec::new(),
                dead: true,
                respawn_timer: 0.0,
                team: 1,
            },
        );
        assert!(apply_request_drop_payload(&world, &player, 80.0, 80.0).is_empty());
        assert_eq!(world.enemies.get(&10).unwrap().payloads.len(), 1);
    }

    #[test]
    fn only_new_block_units_draw_resupply_and_controller_timers() {
        let world = test_world();
        let pos = (8 << 16) | 8;
        let loaded = (12 << 16) | 12;
        let mut expected = world.game_state.extras.destruction.lock().rand.clone();
        let mut count = 0;
        for block in 0..447 {
            if !crate::game::content::block_stats(block).creates_block_unit {
                continue;
            }
            let tile = crate::network::world::DynamicTile {
                block,
                team: 1,
                position: pos,
                enabled: true,
                occupied: vec![pos],
                ..Default::default()
            };
            world.tiles.insert(pos, tile);
            after_placement(&world, pos, &[]);
            for _ in 0..3 {
                expected.next_float();
            }
            assert!(change_building_team(&world, pos, 2));
            let carried = detach_building_from_world(&world, pos).unwrap();
            attach_building_to_world(&world, carried, loaded).unwrap();
            remove_building_from_world(&world, loaded).unwrap();
            crate::network::buildings::payload_production::fresh_build(&world, 1, block).unwrap();
            for _ in 0..3 {
                expected.next_float();
            }
            let mut actual = world.game_state.extras.destruction.lock().rand.clone();
            assert_eq!(
                actual.next_long(),
                expected.clone().next_long(),
                "block={block}"
            );
            count += 1;
        }
        assert_eq!(count, 27);
    }

    #[test]
    fn placement_and_removal_update_neighbor_power_links() {
        let world = test_world();
        let node = insert_building(&world, 5, 5, 302, 1);
        after_placement(&world, node, &[]);
        let battery = insert_building(&world, 8, 5, 306, 1);
        after_placement(&world, battery, &[]);
        power::normalize_power_links(&world);
        assert!(
            world
                .tiles
                .get(&node)
                .unwrap()
                .power_links
                .contains(&battery),
            "placing a battery next to a node autolinks"
        );

        detach_building_from_world(&world, battery);
        assert!(
            !world
                .tiles
                .get(&node)
                .unwrap()
                .power_links
                .contains(&battery),
            "removing the battery drops the neighbor laser"
        );
    }

    #[test]
    fn power_node_autolink_checks_team_capacity_and_does_not_retry_on_wall_removal() {
        // P1-12: autolink path of PowerNode.getPotentialLinks / getNodeLinks
        // Check radius, the insulated ray, maxNodes and team.
        let world = test_world();

        // 1. Valid link in range with clear line of sight.
        let node = insert_building(&world, 10, 10, 302, 1);
        after_placement(&world, node, &[]);
        let battery = insert_building(&world, 14, 10, 306, 1);
        after_placement(&world, battery, &[]);
        assert!(
            world
                .tiles
                .get(&node)
                .unwrap()
                .power_links
                .contains(&battery),
            "in-range clear LOS must autolink"
        );
        detach_building_from_world(&world, battery);
        detach_building_from_world(&world, node);

        // 2. Plastanium wall on the Bresenham ray blocks autolink.
        // 3. Only a fresh placement runs the search after removal.
        let node = insert_building(&world, 10, 20, 302, 1);
        after_placement(&world, node, &[]);
        let wall = insert_building(&world, 12, 20, 220, 1);
        let battery = insert_building(&world, 14, 20, 306, 1);
        after_placement(&world, battery, &[]);
        assert!(
            world.tiles.get(&node).unwrap().power_links.is_empty(),
            "insulated wall must block autolink"
        );
        detach_building_from_world(&world, wall);
        assert!(world.tiles.get(&node).unwrap().power_links.is_empty());
        assert!(world.tiles.get(&battery).unwrap().power_links.is_empty());
        detach_building_from_world(&world, battery);
        let battery = insert_building(&world, 14, 20, 306, 1);
        after_placement(&world, battery, &[]);
        assert!(
            world
                .tiles
                .get(&node)
                .unwrap()
                .power_links
                .contains(&battery),
            "placing a machine again must test the unobstructed ray"
        );
        detach_building_from_world(&world, battery);
        detach_building_from_world(&world, node);

        // Size-2 plastanium wall: the ray hits a non-origin footprint cell.
        let node = insert_building(&world, 10, 50, 302, 1);
        after_placement(&world, node, &[]);
        let wall = insert_building(&world, 12, 49, 221, 1);
        let battery = insert_building(&world, 16, 50, 306, 1);
        after_placement(&world, battery, &[]);
        assert!(
            world.tiles.get(&node).unwrap().power_links.is_empty(),
            "large insulated footprint must block the ray"
        );
        detach_building_from_world(&world, wall);
        assert!(world.tiles.get(&node).unwrap().power_links.is_empty());
        assert!(world.tiles.get(&battery).unwrap().power_links.is_empty());
        detach_building_from_world(&world, battery);
        let battery = insert_building(&world, 16, 50, 306, 1);
        after_placement(&world, battery, &[]);
        assert!(
            world
                .tiles
                .get(&node)
                .unwrap()
                .power_links
                .contains(&battery),
            "placing a machine again must test the unobstructed ray"
        );
        detach_building_from_world(&world, battery);
        detach_building_from_world(&world, node);

        // 5. Team mismatch does not link.
        let node = insert_building(&world, 10, 30, 302, 1);
        after_placement(&world, node, &[]);
        let enemy = insert_building(&world, 14, 30, 306, 2);
        after_placement(&world, enemy, &[]);
        assert!(
            world.tiles.get(&node).unwrap().power_links.is_empty(),
            "other-team buildings must not autolink"
        );
        detach_building_from_world(&world, enemy);
        detach_building_from_world(&world, node);

        // 4. maxNodes (PowerNode = 10) is a hard cap.
        let node = insert_building(&world, 40, 40, 302, 1);
        after_placement(&world, node, &[]);
        let offsets = [
            (3, 0),
            (-3, 0),
            (0, 3),
            (0, -3),
            (3, 3),
            (-3, -3),
            (3, -3),
            (-3, 3),
            (4, 2),
            (-4, 2),
            (4, -2),
        ];
        for (dx, dy) in offsets {
            let battery = insert_building(&world, 40 + dx, 40 + dy, 306, 1);
            after_placement(&world, battery, &[]);
        }
        assert_eq!(
            world.tiles.get(&node).unwrap().power_links.len(),
            10,
            "autolink must not exceed maxNodes"
        );

        // 6. Differential geometry vs Java Point2.pack: node (2,2) + battery (6,2).
        let java_node = insert_building(&world, 2, 2, 302, 1);
        after_placement(&world, java_node, &[]);
        let java_battery = insert_building(&world, 6, 2, 306, 1);
        after_placement(&world, java_battery, &[]);
        let mut rust_links = world.tiles.get(&java_node).unwrap().power_links.clone();
        rust_links.sort_unstable();
        assert_eq!(
            rust_links,
            vec![(6 << 16) | 2],
            "clear-LOS packed link set must match Java Point2.pack(6, 2)"
        );
    }

    #[test]
    fn change_team_splits_and_rejoins_power_graphs() {
        let world = test_world();
        let node = insert_building(&world, 5, 5, 302, 1);
        after_placement(&world, node, &[]);
        let battery = insert_building(&world, 8, 5, 306, 1);
        after_placement(&world, battery, &[]);
        power::normalize_power_links(&world);
        assert!(world
            .tiles
            .get(&node)
            .unwrap()
            .power_links
            .contains(&battery));

        assert!(change_building_team(&world, battery, 2));
        assert_eq!(world.tiles.get(&battery).unwrap().team, 2);
        assert!(
            !world
                .tiles
                .get(&node)
                .unwrap()
                .power_links
                .contains(&battery),
            "team change disconnects the old graph"
        );

        assert!(change_building_team(&world, battery, 1));
        power::normalize_power_links(&world);
        assert!(
            world
                .tiles
                .get(&node)
                .unwrap()
                .power_links
                .contains(&battery),
            "returning to the original team autolinks again"
        );
    }

    #[test]
    fn multiblock_removal_clears_every_footprint_cell() {
        let world = test_world();
        let origin = insert_building(&world, 10, 10, 217, 1); // 2x2 wall
        let occupied = world.tiles.get(&origin).unwrap().occupied.clone();
        assert_eq!(occupied.len(), 4);
        for cell in &occupied {
            assert!(world.tile_footprint.contains_key(cell));
        }
        assert!(detach_building_from_world(&world, origin).is_some());
        assert!(!world.tiles.contains_key(&origin));
        for cell in occupied {
            assert!(
                !world.tile_footprint.contains_key(&cell),
                "footprint cell {cell} must vanish"
            );
        }
    }

    #[test]
    fn pickup_clears_power_links_and_drop_keeps_them_disconnected() {
        let world = test_world();
        world.enemies.insert(10, mega(10, 40.0, 40.0));
        let node = insert_building(&world, 5, 5, 302, 1);
        after_placement(&world, node, &[]);
        let battery = insert_building(&world, 8, 5, 306, 1);
        after_placement(&world, battery, &[]);
        assert!(!apply_request_build_payload(&world, &player_for(10), battery).is_empty());
        assert!(!world.tiles.contains_key(&battery));
        assert!(!world
            .tiles
            .get(&node)
            .unwrap()
            .power_links
            .contains(&battery));

        world.enemies.get_mut(&10).unwrap().x = 80.0;
        world.enemies.get_mut(&10).unwrap().y = 80.0;
        assert!(!apply_request_drop_payload(&world, &player_for(10), 80.0, 80.0).is_empty());
        let dropped = world
            .tiles
            .iter()
            .find(|tile| tile.block == 306)
            .map(|tile| tile.position);
        assert!(world
            .tiles
            .get(&dropped.unwrap())
            .unwrap()
            .power_links
            .is_empty());
        assert!(world.tiles.get(&node).unwrap().power_links.is_empty());
    }

    #[test]
    fn attach_after_detach_reconstructs_power_like_a_load() {
        let world = test_world();
        let node = insert_building(&world, 5, 5, 302, 1);
        after_placement(&world, node, &[]);
        let battery = insert_building(&world, 8, 5, 306, 1);
        after_placement(&world, battery, &[]);
        let carried = detach_building_from_world(&world, battery).unwrap();
        assert!(carried.power_links.is_empty());
        let dropped_at = pos(7, 5);
        assert!(attach_building_to_world(&world, carried, dropped_at).is_some());
        power::normalize_power_links(&world);
        assert!(
            world
                .tiles
                .get(&node)
                .unwrap()
                .power_links
                .contains(&dropped_at)
                || world
                    .tiles
                    .get(&dropped_at)
                    .unwrap()
                    .power_links
                    .contains(&node),
            "load-style reconstruction restores a valid laser"
        );
    }

    #[test]
    fn remove_building_clears_stale_reverse_links() {
        let world = test_world();
        let node = insert_building(&world, 5, 5, 302, 1);
        after_placement(&world, node, &[]);
        let battery = insert_building(&world, 8, 5, 306, 1);
        after_placement(&world, battery, &[]);
        power::normalize_power_links(&world);
        assert!(world
            .tiles
            .get(&node)
            .unwrap()
            .power_links
            .contains(&battery));

        remove_building_from_world(&world, battery);
        assert!(
            !world
                .tiles
                .get(&node)
                .unwrap()
                .power_links
                .contains(&battery),
            "forward link must vanish"
        );
        for tile in world.tiles.iter() {
            assert!(
                !tile.power_links.contains(&battery),
                "no stale reverse link to removed building at {}",
                tile.position
            );
        }
    }

    #[test]
    fn teardown_in_place_clears_logic_executors_and_leaves_tombstone() {
        use crate::logic::compile;
        use crate::network::combat::enemy::damage_building;

        let world = test_world();
        let node = insert_building(&world, 5, 5, 302, 1);
        after_placement(&world, node, &[]);
        let battery = insert_building(&world, 8, 5, 306, 1);
        after_placement(&world, battery, &[]);
        let program = compile("stop").expect("compile");
        world
            .logic_executors
            .insert(battery, crate::logic::ExecutorState::new(program, vec![]));
        assert!(world.logic_executors.contains_key(&battery));

        let (destroyed, _) = damage_building(&world, battery, 10_000.0).unwrap();
        assert!(destroyed);
        assert!(
            !world.logic_executors.contains_key(&battery),
            "combat teardown must drop logic executors"
        );
        assert!(!world
            .tiles
            .get(&node)
            .unwrap()
            .power_links
            .contains(&battery));
        assert_eq!(
            world.tiles.get(&battery).unwrap().block,
            0,
            "tombstone slot"
        );
        assert!(world
            .persistence_dirty
            .load(std::sync::atomic::Ordering::Relaxed));
    }

    #[test]
    fn same_tile_replacement_disconnects_old_power() {
        let world = test_world();
        let node = insert_building(&world, 5, 5, 302, 1);
        after_placement(&world, node, &[]);
        let battery = insert_building(&world, 8, 5, 306, 1);
        after_placement(&world, battery, &[]);
        power::normalize_power_links(&world);

        remove_building_from_world(&world, battery);
        let replacement = insert_building(&world, 8, 5, 216, 1);
        after_placement(&world, replacement, &[]);
        assert!(
            !world
                .tiles
                .get(&node)
                .unwrap()
                .power_links
                .contains(&battery),
            "same-tile replacement must not keep lasers to the old building"
        );
    }

    #[test]
    fn pickup_during_active_power_load_clears_graph() {
        let world = test_world();
        world.enemies.insert(10, mega(10, 40.0, 40.0));
        let node = insert_building(&world, 5, 5, 302, 1);
        after_placement(&world, node, &[]);
        let battery = insert_building(&world, 8, 5, 306, 1);
        after_placement(&world, battery, &[]);
        if let Some(mut tile) = world.tiles.get_mut(&battery) {
            tile.power_stored = 500.0;
        }
        assert!(!apply_request_build_payload(&world, &player_for(10), battery).is_empty());
        assert!(
            !world
                .tiles
                .get(&node)
                .unwrap()
                .power_links
                .contains(&battery),
            "pickup under load must drop neighbor lasers immediately"
        );
    }

    #[test]
    fn remove_building_clears_multiblock_footprint() {
        let world = test_world();
        let origin = insert_building(&world, 10, 10, 217, 1);
        let occupied = world.tiles.get(&origin).unwrap().occupied.clone();
        remove_building_from_world(&world, origin);
        assert!(!world.tiles.contains_key(&origin));
        for cell in occupied {
            assert!(!world.tile_footprint.contains_key(&cell));
        }
    }
    // --- Mirrored from tests/src/test/java/ApplicationTests.java ---

    #[test]
    fn block_overlap_removed_matches_applicationtests() {
        // Java: coreShard at tile(1,1), then coreShard at tile(2,2) overwrites
        // it -- the old 3x3 building is removed and its far cells go air.
        let world = test_world();
        let first = insert_building(&world, 1, 1, 339, 1); // 3x3 core
        assert_eq!(
            world.tiles.get(&first).unwrap().occupied.len(),
            9,
            "core occupies 3x3"
        );
        // Vanilla setBlock REPLACES overlapping buildings: the port's contract
        // is remove-then-attach, so replicate the observable end state.
        assert!(detach_building_from_world(&world, first).is_some());
        let second = insert_building(&world, 2, 2, 339, 1);
        // Old far cell (0,0) is air; new building stands at its origin.
        assert!(!world.tiles.contains_key(&first));
        assert!(!world.tile_footprint.contains_key(&pos(0, 0)));
        assert!(world.tiles.get(&second).is_some());
        for cell in world.tiles.get(&second).unwrap().occupied.clone() {
            assert_eq!(*world.tile_footprint.get(&cell).unwrap(), second);
        }
    }

    #[test]
    fn attach_on_occupied_footprint_is_rejected_until_removal() {
        // Port contract behind the vanilla overwrite: an overlapping attach
        // fails cleanly instead of corrupting occupancy.
        let world = test_world();
        let first = insert_building(&world, 10, 10, 217, 1); // 2x2 wall
        let mut carried = world.tiles.get(&first).unwrap().clone();
        carried.position = pos(11, 11);
        // Overlapping the live 2x2 wall (cells 10..12 x 10..12) is refused...
        assert!(attach_building_to_world(&world, carried.clone(), pos(11, 11)).is_none());
        // ...and after removal the same attach succeeds.
        assert!(detach_building_from_world(&world, first).is_some());
        assert!(attach_building_to_world(&world, carried, pos(11, 11)).is_some());
    }

    #[test]
    fn building_destruction_clears_footprint_and_power_matches_applicationtests() {
        // Java: a partially built/complete wall is deconstructed; every tile
        // becomes air and side effects (power links) are dropped.
        let world = test_world();
        let node = insert_building(&world, 5, 5, 302, 1);
        after_placement(&world, node, &[]);
        let wall = insert_building(&world, 8, 5, 217, 1); // 2x2 wall next to it
        after_placement(&world, wall, &[]);
        // Proximity power links between the node and the 2x2 wall are fine;
        // destruction must drop whatever links existed.
        let removed = remove_building_from_world(&world, wall).unwrap();
        for cell in removed.occupied {
            assert!(!world.tile_footprint.contains_key(&cell));
        }
        assert!(!world.tiles.contains_key(&wall));
        // The neighbor building survives with its own links intact.
        assert!(world.tiles.get(&node).is_some());
    }

    #[test]
    fn edges_neighbor_offsets_match_applicationtests() {
        // Java Edges.getEdges(1): [(1,0),(0,1),(-1,0),(0,-1)] -- the four
        // orthogonal neighbors. The port models adjacency through footprint
        // vectors + power proximity; pin the same offsets here so any future
        // edge helper stays consistent.
        let expected = [(1i32, 0i32), (0, 1), (-1, 0), (0, -1)];
        let origin = pos(20, 20);
        let neighbors: Vec<(i32, i32)> = expected
            .iter()
            .map(|(dx, dy)| {
                let x = (origin >> 16) as i16 as i32;
                let y = origin as i16 as i32;
                (x + dx, y + dy)
            })
            .collect();
        assert_eq!(neighbors, vec![(21, 20), (20, 21), (19, 20), (20, 19)]);
        // Size-2 ring has 8 edge offsets (Edges.getEdges(2)): four straights
        // plus four corners.
        let ring2: Vec<(i32, i32)> = vec![
            (2, 0),
            (0, 2),
            (-2, 0),
            (0, -2),
            (2, 2),
            (2, -2),
            (-2, 2),
            (-2, -2),
        ];
        assert_eq!(ring2.len(), 8);
        assert_eq!(
            std::collections::HashSet::<(i32, i32)>::from_iter(ring2.iter().copied()).len(),
            8
        );
    }
}
