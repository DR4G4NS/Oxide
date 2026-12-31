//! Persistence: world snapshot/persist, PersistenceWorker, load_tiles, TypeIO
//! envelope codecs and construct-finish frames. The listener adapter
//! re-exports these through crate::network::listener::*.

pub(crate) mod autosave;

#[cfg(test)]
pub(crate) mod tile_tests;

use crate::network::codec::Writes;
use crate::network::economy::payload::unit_cargo_area;
use crate::network::world::*;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Cursor, Error, ErrorKind};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::network::economy::*;
use crate::network::protocol::*;
use crate::network::units::*;
use crate::network::world::*;
use crate::state::game_state::{GameMode, GameState};
use dashmap::DashMap;
use tracing::{debug, info, warn};

use crate::network::buildings::construction::block_footprint_in;
use crate::network::decoders::{read_typeio_object_raw, BuildPlan};

pub(crate) fn apply_loaded_fires(
    world: &DynamicWorld,
    fires: &[(i32, crate::network::buildings::puddles::FireState)],
) {
    for (position, fire) in fires {
        world.puddles.restore_fire(*position, fire.clone());
    }
}

pub(crate) fn apply_loaded_puddles(world: &DynamicWorld, puddles: &[PersistedPuddle]) {
    use crate::network::buildings::puddles::{puddle_world_center, PuddleState};
    for p in puddles {
        world.puddles.restore(
            p.position,
            PuddleState {
                center: p.center.unwrap_or_else(|| puddle_world_center(p.position)),
                entity_id: p.entity_id,
                liquid: p.liquid,
                amount: p.amount,
                accepting: 0.0,
                spread_mask: 0b1111,
                update_time: 0.0,
            },
        );
    }
}

// Small legacy lists retain the original acceptance rules. Dense maps
// can exceed that historical ceiling. Bound the additional records by
// actual map area and require distinct, in-bounds origins.
fn bounded_map_damage(rows: &[PersistedBaseBuildingHealth], width: i32, height: i32) -> bool {
    if rows.len() <= 4096 {
        return true;
    }
    if rows.len() > (width.max(0) as usize).saturating_mul(height.max(0) as usize) {
        return false;
    }
    let mut seen = HashSet::with_capacity(rows.len());
    rows.iter().all(|row| {
        (0..width).contains(&(row.position >> 16))
            && (0..height).contains(&i32::from(row.position as i16))
            && seen.insert(row.position)
    })
}

/// Reinstall the complete dynamic map for new snapshots. Legacy saves
/// only contain changes to the template, including explicit empty cells.
pub(crate) fn apply_loaded_tiles(world: &DynamicWorld, loaded: &LoadedWorld) {
    let extras = &world.game_state.extras;
    extras.floor_overrides.clear();
    extras.overlay_overrides.clear();
    extras.terrain_data.clear();
    for &(position, data) in &loaded.terrain.data {
        extras.terrain_data.insert(position, data);
    }
    for &(pos, floor) in &loaded.terrain.floors {
        extras.floor_overrides.insert(pos, floor);
    }
    for &(pos, ore) in &loaded.terrain.overlays {
        extras.overlay_overrides.insert(pos, ore);
    }
    world.navigation_revision.fetch_add(1, Ordering::Relaxed);
    world.strategy.near_solid.write().clear();
    *world.strategy.indexed_deletions.write() = None;
    world.tile_footprint.clear();
    if loaded.core_team_order.is_some() {
        // An empty list in a complete checkpoint can mean the operator
        // cleared a rally point inherited from the original MSAV.
        world.building_commands.clear();
        world.tiles.clear();
    } else {
        let covered: Vec<_> = loaded
            .tiles
            .iter()
            .flat_map(|t| t.occupied.clone())
            .collect();
        for p in covered {
            world.tiles.remove(&p);
        }
    }
    for tile in loaded.tiles.iter() {
        note_building_generation(tile.generation);
        world.tiles.insert(tile.position, tile.value().clone());
    }
    crate::network::buildings::construction::index_footprints(world);
    crate::network::combat::enemy::restore_base_buildings(world, &loaded.base_building_health);
    crate::network::buildings::construction::replacement::reconcile_map_origins(
        world,
        loaded.core_team_order.is_some(),
    );
    if loaded.core_team_order.is_some() {
        crate::network::buildings::power::restore_saved_links(world);
    } else {
        // Before full tile snapshots, damage on unedited map buildings
        // lived in a separate origin list. Both the block and owner were
        // checked against the template when restoring the base registry.
        // A saved tile, even at the same origin, takes precedence.
        for entry in &loaded.base_building_health {
            let pos = entry.position;
            if loaded.tiles.contains_key(&pos) {
                continue;
            }
            let hp = world.base_buildings.get(&pos).map(|b| b.health);
            if let Some(health) = hp {
                if let Some(mut live) = world.tiles.get_mut(&pos) {
                    live.health = health;
                }
            }
        }
        crate::network::buildings::power::normalize_power_links(world);
    }
    crate::network::buildings::construction::terrain::restored(world, &loaded.terrain);
    if let Some(order) = &loaded.terrain.building_order {
        *extras.buildings.lock() = order.restore();
    }
    if let Some(saved) = &loaded.terrain.heat {
        let within = |p: i32| {
            (0..world.width).contains(&(p >> 16))
                && (0..world.height).contains(&i32::from(p as i16))
        };
        if let Some(contacts) = saved.restore(&world.tiles, within) {
            *world.strategy.heat.lock() = contacts;
        }
    }
    crate::network::units::mining::reload_ores(world);
}

pub(crate) fn apply_loaded_team_cores(world: &DynamicWorld, loaded: &LoadedWorld) {
    if let Some(order) = &loaded.core_team_order {
        world.team_core_lists.clear();
        world.cores.clear();
        world.strategy.core_order.reset(order);
    }
    for core in &loaded.team_cores {
        crate::network::world::register_team_core(
            world,
            core.team,
            TeamCore {
                position: core.position,
                block: core.block,
                health: core.health,
                max_health: crate::game::content::block_health(core.block),
            },
        );
    }
    if let Some(health) = loaded
        .core_health
        .filter(|_| loaded.core_team_order.is_none())
    {
        let primary = crate::network::world::team_core_snapshot(world, 1)
            .first()
            .copied();
        if let Some(mut first) = primary {
            first.health = health.min(first.max_health);
            if let Some(mut tile) = world
                .tiles
                .get_mut(&first.position)
                .filter(|t| t.team == 1 && t.block == first.block)
            {
                tile.health = first.health;
            }
            crate::network::world::register_team_core(world, 1, first);
        } else {
            // Map without a sharded core (custom): synthesize the legacy one.
            crate::network::world::register_team_core(
                world,
                1,
                TeamCore {
                    position: world.core_position,
                    block: (339..=344)
                        .find(|&id| crate::game::content::block_health(id) == world.core_max_health)
                        .unwrap_or(339),
                    health: health.min(world.core_max_health),
                    max_health: world.core_max_health,
                },
            );
        }
    }
    if loaded.core_team_order.is_some() || loaded.core_health.is_some() {
        let health = world.cores.get(&1).map_or(0., |entry| entry.health);
        *world.game_state.core_health.write() = health;
    }
}

/// Applies the persisted per-team item inventories onto a world loaded from
/// a save: team 1 was already restored into `GameState.core_items` (the
/// legacy field), so only the OTHER teams are inserted into
/// `GameState.team_items` (a fresh save from a v<=10 file has none).
pub(crate) fn apply_loaded_team_items(world: &DynamicWorld, loaded: &LoadedWorld) {
    world.game_state.extras.legacy_core_links.write().clear();
    world.game_state.team_items.clear();
    for entry in &loaded.team_items {
        world
            .game_state
            .team_items
            .insert(entry.team, entry.items.clone());
    }
}

/// ASTRA R02: restore live Rules after map + Gamemode resolution. Empty JSON
/// (pre-revision-15 saves) keeps the map-derived `WaveRules`. Operator
/// overrides still apply after this in `host_map` / listener start.
pub(crate) fn apply_loaded_wave_rules(world: &DynamicWorld, loaded: &LoadedWorld) {
    if !loaded.rules_json.is_empty() {
        let parsed = parse_wave_rules(&loaded.rules_json);
        parsed.publish_settings(&world.game_state);
        *world.wave_rules.write() = parsed;
    }
    crate::network::buildings::area::loaded(world);
    crate::network::simulation::objectives::restore_flags(world, &loaded.logic_flags);
    *world.game_state.extras.campaign.lock() = loaded.campaign.clone();
    // A normal match resumes live. A managed base lost to a forced
    // defeat must stay lost even if a physical core was still standing.
    let lost = loaded
        .campaign
        .active
        .as_ref()
        .is_some_and(|id| !loaded.campaign.bases[id].has_core);
    let winner = lost.then(|| world.wave_rules.read().wave_team);
    *world.strategy.winner.lock() = winner;
    world
        .game_state
        .game_over
        .store(lost, std::sync::atomic::Ordering::Release);
    if let Some(words) = loaded.logic_random {
        world.game_state.extras.restore_logic_random(words);
    }
}

pub(crate) fn checkpoint_rules_json(world: &DynamicWorld) -> String {
    let rules = world.wave_rules.read();
    let map_rules = crate::engine::world_stream::inspect_metadata(&world.network_template)
        .map(|metadata| metadata.rules)
        .unwrap_or_default();
    crate::network::units::serialize_live_rules_json(&map_rules, &rules)
}

/// The legacy driver field also stores heat. Several producers can feed
/// the same conductor, so its sum can exceed one HeatSource's output.
fn valid_angle_or_heat(tile: &DynamicTile) -> bool {
    let value = tile.mass_driver_rotation;
    value.is_finite()
        && match tile.block {
            271 => crate::network::buildings::driver::valid_angle(value),
            206..=208 => value >= 0.,
            418 => {
                (0.0..=crate::game::content::block_stats(tile.block).heat_output).contains(&value)
            }
            _ => (0.0..360.0).contains(&value),
        }
}

/// Rotation in a live building can hold more than a placement direction.
/// Sorters and overflow gates alternate independently on each side. A
/// payload router can skip the input while turning from south to east.
fn saved_rotation(tile: &DynamicTile) -> bool {
    tile.rotation
        <= match tile.block {
            264 | 265 | 268 | 269 => 15,
            // Native maps and older MSAVs can carry a distributor port in
            // this byte. Modern per-item cursors live in BuildingData.
            267 => 7,
            399 | 401 => 4,
            _ => 3,
        }
}

fn infinite_effect(effect: i16, time: f32, statuses: &[crate::game::status::ActiveStatus]) -> bool {
    time == f32::INFINITY
        && effect >= 0
        && statuses
            .first()
            .is_some_and(|s| s.effect == effect && s.time == time)
}

pub fn load_tiles(path: &Path, map_size: Option<(i32, i32)>) -> std::io::Result<LoadedWorld> {
    load_tiles_from(path, map_size, None)
}

pub(super) fn load_tiles_from(
    path: &Path,
    map_size: Option<(i32, i32)>,
    source: Option<(&[u8], crate::compat_target::SimulationVersion)>,
) -> std::io::Result<LoadedWorld> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return Ok(LoadedWorld {
                tiles: DashMap::new(),
                core_items: None,
                wave: None,
                wave_time: None,
                core_health: None,
                enemies: Vec::new(),
                base_building_health: Vec::new(),
                players: Vec::new(),
                building_commands: Vec::new(),
                unit_orders: Vec::new(),
                assembler_drones: Vec::new(),
                map_name: None,
                team_build_plans: crate::engine::typeio::TeamBlocks::default(),
                team_cores: Vec::new(),
                core_team_order: None,
                team_items: Vec::new(),
                simulation_time: None,
                logic_flags: Vec::new(),
                game_stats: crate::state::game_state::GameStats::default(),
                puddles: Vec::new(),
                fires: Vec::new(),
                weather: None,
                falls: Vec::new(),
                pending_cap_deaths: Vec::new(),
                driver_bolts: Vec::new(),
                launches: Vec::new(),
                entity_groups: None,
                combat: None,
                logic_random: None,
                terrain_seed: None,
                map_start: None,
                campaign: Default::default(),
                rules_json: String::new(),
                static_fog: None,
                markers: None,
                terrain: TerrainEdits::default(),
            })
        }
        Err(err) => return Err(err),
    };
    let saved = decode_checkpoint(&bytes)?;
    materialize_checkpoint(
        saved,
        &bytes,
        map_size.unwrap_or((MAP_WIDTH, MAP_HEIGHT)),
        source,
    )
}

pub(super) fn decode_checkpoint(bytes: &[u8]) -> std::io::Result<PersistedWorldCompat> {
    serde_json::from_slice(bytes).map_err(|err| Error::new(ErrorKind::InvalidData, err))
}

// Before the authority field existed, an active RTS target was the only
// record of CommandAI. A later save can explicitly store DefaultAi alongside
// a leftover order. Only inspect field presence for ambiguous, valid orders.
// Ignore the rest of the JSON without buffering another copy of the world.
fn restore_legacy_commands(
    bytes: &[u8],
    enemies: &mut [EnemyUnit],
    orders: &[UnitOrder],
) -> std::io::Result<()> {
    #[derive(serde::Deserialize)]
    struct Roster {
        enemies: Vec<Controller>,
    }
    #[derive(serde::Deserialize)]
    struct Controller {
        id: i32,
        authority: Option<serde::de::IgnoredAny>,
    }

    // As in the live order map the last valid record for an ID wins.
    let mut active = HashSet::new();
    for order in orders {
        if unit_order_has_active_rts_target(order) {
            active.insert(order.unit_id);
        } else {
            active.remove(&order.unit_id);
        }
    }
    if !enemies
        .iter()
        .any(|u| u.authority == UnitAuthority::DefaultAi && active.contains(&u.id))
    {
        return Ok(());
    }
    let roster: Roster =
        serde_json::from_slice(bytes).map_err(|e| Error::new(ErrorKind::InvalidData, e))?;
    for unit in roster.enemies {
        if unit.authority.is_some() {
            active.remove(&unit.id);
        }
    }
    for unit in enemies {
        if unit.authority == UnitAuthority::DefaultAi && active.contains(&unit.id) {
            unit.authority = UnitAuthority::Command;
        }
    }
    Ok(())
}

pub(super) fn materialize_checkpoint(
    saved: PersistedWorldCompat,
    bytes: &[u8],
    (map_width, map_height): (i32, i32),
    source: Option<(&[u8], crate::compat_target::SimulationVersion)>,
) -> std::io::Result<LoadedWorld> {
    let (
        saved,
        core_items,
        wave,
        wave_time,
        core_health,
        saved_enemies,
        base_building_health,
        saved_players,
        saved_building_commands,
        saved_unit_orders,
        assembler_drones,
        map_name,
        team_build_plans,
        core_team_order,
        saved_team_cores,
        saved_team_items,
        saved_simulation_time,
        saved_logic_flags,
        saved_game_stats,
        saved_puddles,
        saved_fires,
        saved_weather,
        falls,
        pending_cap_deaths,
        driver_bolts,
        launches,
        entity_groups,
        combat,
        saved_random,
        terrain_seed,
        map_start,
        saved_campaign,
        saved_rules_json,
        static_fog,
        markers,
        terrain,
    ) = match saved {
        PersistedWorldCompat::Current(mut saved) => {
            check_checkpoint_limits(&saved)?;
            saved.campaign.validate()?;
            if let Some(id) = saved.campaign.active.as_deref() {
                let rules = parse_wave_rules(&saved.rules_json);
                if saved.map_start.is_some()
                    || saved.map_name != id
                    || rules.details.sector.as_deref() != Some(id)
                    || crate::game::campaign::playable(id)
                        .is_none_or(|(planet, _)| rules.planet != planet)
                {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "campaign sector does not match the saved world",
                    ));
                }
            }
            let health_limit = (339..=344)
                .map(crate::game::content::block_health)
                .fold(initial_core_health(), f32::max);
            if !matches!(saved.version, 1..=15)
                || saved
                    .core_team_order
                    .as_ref()
                    .is_some_and(|order| order.len() > 256)
                || saved.team_cores.len()
                    > (map_width.max(0) as usize).saturating_mul(map_height.max(0) as usize)
                || saved
                    .falls
                    .len()
                    .saturating_add(saved.pending_cap_deaths.len())
                    > saved.enemies.len()
                || !crate::state::launch::Flight::valid_group(&saved.launches)
                || saved.driver_bolts.len()
                    > (map_width.max(0) as usize).saturating_mul(map_height.max(0) as usize)
                || saved
                    .driver_bolts
                    .iter()
                    .any(|b| !b.valid(map_width, map_height))
                || saved.team_items.len() > 256
                || saved.core_items.len() > 256
                || saved.core_items.iter().any(|amount| *amount < 0)
                || saved.wave == 0
                || !saved.wave_time.is_finite()
                || saved.wave_time < 0.0
                || !saved.core_health.is_finite()
                || !(0.0..=health_limit).contains(&saved.core_health)
                || !bounded_map_damage(&saved.base_building_health, map_width, map_height)
                || saved
                    .base_building_health
                    .iter()
                    .any(|entry| !entry.health.is_finite() || entry.health <= 0.0)
                || !(saved.simulation_time as f32).is_finite()
                || saved.simulation_time < 0.0
                || saved
                    .timer_time
                    .is_some_and(|v| !v.is_finite() || v < 0. || v > saved.simulation_time)
                || saved.carried_timer_time.is_some_and(|v| {
                    saved.timer_time.is_some()
                        || !(v as f32).is_finite()
                        || v <= saved.simulation_time
                })
                || saved
                    .logic_flags
                    .iter()
                    .any(|(name, value)| name.len() > 64 || !value.is_finite())
                || saved.weather.as_ref().is_some_and(|v| {
                    !v.valid()
                        || v.entries
                            .iter()
                            .any(|entry| saved.enemies.iter().any(|u| u.id == entry.entity_id))
                })
                || saved.fires.iter().any(|(position, fire)| {
                    !fire.valid()
                        || !(0..map_width).contains(&(position >> 16))
                        || !(0..map_height).contains(&i32::from(*position as i16))
                })
                || saved.puddles.iter().any(|puddle| {
                    !puddle.amount.is_finite()
                        || !(0.0..=70.0).contains(&puddle.amount)
                        || crate::game::content::liquid_stats(puddle.liquid).is_none()
                        || puddle
                            .center
                            .is_some_and(|(x, y)| !x.is_finite() || !y.is_finite())
                        || puddle.entity_id < 0
                })
                || saved.entity_groups.as_ref().is_some_and(|g| !g.valid())
            {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "invalid persisted world state",
                ));
            }
            // Versions 1..=7 used a temporary 10,000-of-every-item bootstrap.
            // Reset only unmistakable scaffold saves; preserve normal games.
            let legacy_bootstrap = saved.version <= 7
                && saved.core_items.len() == 20
                && saved.core_health <= 0.0
                && saved
                    .core_items
                    .iter()
                    .skip(1)
                    .all(|amount| *amount >= 9_000);
            if legacy_bootstrap {
                saved.core_items = GameState::initial_core_items();
                saved.wave = 1;
                // First wave at the default initial spacing (60 s), matching
                // the fresh-map policy instead of the old 3-second spawn.
                saved.wave_time = crate::network::units::DEFAULT_INITIAL_WAVE_SPACING;
                saved.core_health = 6_000.0;
                saved.enemies.clear();
                saved.players.clear();
            }
            // P0-10: migrate old checkpoints that smuggled the unit-factory
            // command as a `[254, command]` suffix inside `config` into the
            // typed `factory_command` field, so `config` is a pure TypeIO
            // object from here on and serializers never emit the marker.
            for tile in &mut saved.tiles {
                if matches!(tile.block, 377..=379) && tile.factory_command.is_none() {
                    if let Some(index) = tile
                        .config
                        .iter()
                        .position(|byte| *byte == FACTORY_COMMAND_MARKER)
                    {
                        let command = tile.config.get(index + 1).copied().filter(|c| *c <= 9);
                        tile.config.truncate(index);
                        tile.factory_command = command;
                    }
                }
            }
            (
                saved.tiles,
                Some(saved.core_items),
                Some(saved.wave),
                Some(saved.wave_time),
                Some(saved.core_health),
                saved.enemies,
                saved.base_building_health,
                saved.players,
                saved.building_commands,
                saved.unit_orders,
                saved.assembler_drones,
                (!saved.map_name.is_empty()).then_some(saved.map_name),
                saved.team_build_plans,
                saved.core_team_order,
                saved.team_cores,
                saved.team_items,
                Some(crate::state::clock::ClockValue {
                    tick: saved.simulation_time,
                    timers: saved
                        .carried_timer_time
                        .or(saved.timer_time)
                        .unwrap_or(saved.simulation_time),
                }),
                saved.logic_flags,
                saved.game_stats,
                saved.puddles,
                saved.fires,
                saved.weather,
                saved.falls,
                saved.pending_cap_deaths,
                saved.driver_bolts,
                saved.launches,
                saved.entity_groups,
                saved.combat,
                saved.logic_random,
                saved.terrain_seed,
                saved.map_start,
                saved.campaign,
                saved.rules_json,
                saved
                    .static_fog
                    .as_deref()
                    .map(|bytes| crate::game::fog::Fog::decode(bytes, map_width, map_height))
                    .transpose()?,
                saved
                    .markers
                    .as_deref()
                    .map(crate::engine::world_stream::markers::Map::decode)
                    .transpose()?,
                saved.terrain,
            )
        }
        PersistedWorldCompat::Legacy(tiles) => (
            tiles,
            None,
            None,
            None,
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            None,
            crate::engine::typeio::TeamBlocks::default(),
            None,
            Vec::new(),
            Vec::new(),
            None,
            Vec::new(),
            crate::state::game_state::GameStats::default(),
            Vec::new(),
            Vec::new(),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            None,
            None,
            None,
            None,
            None,
            Default::default(),
            String::new(),
            None,
            None,
            TerrainEdits::default(),
        ),
    };
    let within_map = |p: i32| {
        (0..map_width).contains(&(p >> 16)) && (0..map_height).contains(&i32::from(p as i16))
    };
    use crate::game::content::block_navigation;
    if terrain.indexed_metals.is_some_and(|bits| bits > 3)
        || !crate::network::units::nearby::sites::checkpoint::valid(&terrain.site_order, within_map)
        || !terrain.floors.is_sorted_by(|a, b| a.0 < b.0)
        || !terrain.overlays.is_sorted_by(|a, b| a.0 < b.0)
        || !terrain.data.is_sorted_by(|a, b| a.0 < b.0)
        || terrain.data.iter().any(|e| !within_map(e.0))
        || terrain.spawn_order.iter().any(|&(x, y)| {
            !(0..map_width).contains(&i32::from(x)) || !(0..map_height).contains(&i32::from(y))
        })
        || terrain
            .floors
            .iter()
            .any(|&(pos, floor)| !within_map(pos) || !block_navigation(floor).placeable_floor)
        || terrain
            .overlays
            .iter()
            .any(|&(pos, ore)| !within_map(pos) || (ore != 0 && !block_navigation(ore).overlay))
    {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "invalid terrain layer or position",
        ));
    }
    let tiles = DashMap::new();
    for mut tile in saved {
        // Empty overrides use no health. Old checkpoints can contain
        // the former sentinel, zero or Air's content health (-1).
        if tile.block == 0 && matches!(tile.health, -1.0 | f32::MAX) {
            tile.health = 0.;
        }
        crate::network::buildings::logic_io::restore_canvas(&mut tile);
        crate::network::combat::force::restore_legacy(
            &mut tile,
            saved_simulation_time.map_or(0., |t| t.timers as f32),
        );
        if !tile.modifiers.valid()
            || (tile.modifiers.site_cost_multiplier.is_some()
                && !crate::network::buildings::construction::is_construct_block(tile.block))
            || !tile.valid_building_data()
            || !crate::network::buildings::turret::restore(&mut tile)
        {
            continue;
        }
        let x = (tile.position >> 16) as i16 as i32;
        let y = tile.position as i16 as i32;
        let payload_valid = tile.payload.as_deref_mut().is_none_or(|payload| {
            let accepted = if tile.block == 416 {
                let (kind, id) = match &*payload {
                    CarriedPayload::Unit(u) => (6, u.unit_type),
                    CarriedPayload::Build(b) => (1, b.tile.block),
                };
                crate::network::buildings::payload_source::selected(&tile.config)
                    .is_some_and(|s| s.kind == kind && s.content == id)
            } else if matches!(tile.block, 406 | 407) {
                matches!(payload, CarriedPayload::Build(build)
                    if crate::game::building::construction(tile.block,build.tile.block).is_some())
            } else if is_unit_payload_block(tile.block) {
                // A save holds an existing input OR completed output. Incoming
                // acceptPayload rejects factory output and upgraded units.
                matches!(payload, CarriedPayload::Unit(_))
            } else {
                payload_block_limit(tile.block)
                    .is_some_and(|limit| payload_fits_limit(payload, limit))
                    && payload_block_accepts(tile.block, payload)
            };
            // A derelict ruin can still contain a unit from its former
            // owner (e.g. the disabled conveyors in Serpulo sector 92).
            // Live buildings and players must still own their cargo.
            let team = match &*payload {
                CarriedPayload::Unit(u) if tile.team == 0 && !tile.enabled => u.team,
                _ => tile.team,
            };
            accepted && validate_cargo(payload, team, Some(tile.block))
        });
        // ConstructBuild uses the legacy slots for two *block* IDs and
        // per-requirement triples, not a carried item or payload progress.
        let construct = (5..=20).contains(&tile.block);
        let payload_accum_valid = if construct {
            let current = i16::try_from(tile.stored_amount).unwrap_or(-1);
            (1..447).contains(&current)
                && !(5..=20).contains(&current)
                && crate::network::buildings::construct_block_id(current) == tile.block
                && (0..447).contains(&tile.stored_item)
                && tile.production_progress <= 1.0
                && (tile.payload_accum.is_empty()
                    || (tile.payload_accum.len()
                        == crate::game::content::block_requirements(current).len() * 3
                        && tile.payload_accum.as_chunks::<3>().0.iter().all(|row| {
                            // A refund can bring an overfilled core down to
                            // capacity. Rule changes can also lower the price
                            // below an already accrued amount.
                            row[0].abs() <= 1_000_000.
                                && (0.0..=1_000_000.0).contains(&row[1])
                                && row[2].abs() <= 1_000_000.
                                && row[2].fract() == 0.0
                        })))
        } else if matches!(tile.block, 404 | 405) {
            tile.payload
                .as_deref()
                .map_or(tile.payload_accum.is_empty(), |payload| {
                    carried_payload_requirements(payload).is_some_and(|(_, requirements)| {
                        (tile.payload_accum.is_empty()
                            || tile.payload_accum.len() == requirements.len())
                            && tile.payload_accum.iter().all(|value| {
                                value.is_finite() && (0.0..=1_000_000.).contains(value)
                            })
                    })
                })
        } else if is_unit_payload_block(tile.block) || matches!(tile.block, 393..=396) {
            tile.payload_accum.is_empty()
                || (tile.payload_accum.len() == 2
                    && tile.payload_accum.iter().all(|value| {
                        value.is_finite()
                            && value.abs()
                                <= crate::network::economy::payload::entry_limit(&tile) + 0.5
                    }))
        } else {
            tile.payload_accum.is_empty()
        };
        let payload_progress_limit = match tile.block {
            382 | 383 | 389..=392 => 1.0,
            398 | 399 => 45.0,
            400 | 401 => 35.0,
            402 => 220.0,
            403 => 230.0,
            404 | 405 => 1_000_000.0,
            408 | 409 => 1.0,
            _ => 0.0,
        };
        // Keep the legacy allowance for older saves. A filled sandbox
        // source can carry 10,000 units after a single live update.
        let max_liquid = crate::game::content::block_stats(tile.block)
            .liquid_capacity
            .max(3_000.);
        if (0..map_width).contains(&x)
            && (0..map_height).contains(&y)
            && (0..447).contains(&tile.block)
            && saved_rotation(&tile)
            && (construct || (-1..22).contains(&tile.stored_item))
            && if tile.block == 281 {
                // A manifold unit ID, or -1 until the loader is tethered.
                tile.stored_amount >= -1
            } else {
                (0..=1_000_000).contains(&tile.stored_amount)
            }
            && tile.production_progress.is_finite()
            && (tile.production_progress >= 0.0
                // The last force-projector cooling step can cross zero.
                || matches!(tile.block, 249 | 366) && tile.production_progress >= -100.0)
            && tile.transport_progress.is_finite()
            && (tile.transport_progress >= 0.0
                || (matches!(tile.block, 272..=276 | 280) && tile.transport_progress >= -1.0))
            && tile.ammo_units.is_finite()
            // RegenProjector stores totalTime in this legacy slot. It
            // accumulates warmup without an ammunition cap.
            && tile.ammo_units >= 0.
            && (tile.block == REGEN_PROJECTOR_BLOCK || tile.ammo_units <= 1000.)
            && tile.inventory.len() <= 64
            && tile
                .inventory
                .iter()
                .all(|(item, amount)| (0..22).contains(item) && (0..=1_000_000).contains(amount))
            && storage_capacity(tile.block)
                .is_none_or(|capacity| tile.inventory.iter().all(|(_, amount)| *amount <= capacity))
            && tile.power_stored.is_finite()
            && (0.0..=50_000.0).contains(&tile.power_stored)
            && (-1..12).contains(&tile.stored_liquid)
            && tile.liquid_amount.is_finite()
            && (0.0..=max_liquid).contains(&tile.liquid_amount)
            && tile.output_liquid_amount.is_finite()
            && (0.0..=3_000.0).contains(&tile.output_liquid_amount)
            && tile.junction_items.len() <= 24
            && tile
                .junction_items
                .iter()
                .all(|(direction, item, remaining)| {
                    *direction < 4
                        && (0..22).contains(item)
                        && remaining.is_finite()
                        && (0.0..=26.0).contains(remaining)
                })
            && tile.mass_driver_incoming.len() <= 64
            && tile
                .mass_driver_incoming
                .iter()
                .all(|(source, item, amount, remaining)| {
                    *source >= 0
                        && (0..22).contains(item)
                        && (1..=120).contains(amount)
                        && remaining.is_finite()
                        && (0.0..=200.0).contains(remaining)
                })
            && (tile.block == 271 || tile.mass_driver_incoming.is_empty())
            && valid_angle_or_heat(&tile)
            && tile.mass_driver_waiting.len() <= 64
            && tile
                .mass_driver_waiting
                .iter()
                .all(|position| *position >= 0)
            && (tile.block == 271 || tile.mass_driver_waiting.is_empty())
            && tile.payload_progress.is_finite()
            && (0.0..=payload_progress_limit).contains(&tile.payload_progress)
            && tile.payload_rotation.is_finite()
            && payload_valid
            && payload_accum_valid
            && (matches!(tile.block, 398..=409 | 416 | 417)
                || matches!(tile.block, 393..=396)
                || is_unit_payload_block(tile.block)
                || (tile.payload.is_none() && tile.payload_progress == 0.0))
            && tile.health.is_finite()
            && (tile.health == 0.0
                || (0.0..=crate::game::content::block_health(tile.block)).contains(&tile.health))
        {
            if tile.block != 0 && tile.health == 0.0 {
                tile.health = crate::game::content::block_health(tile.block);
            }
            // Round 74: legacy saves can hold hundreds of items in one stack
            // conveyor stretch (the unbounded batch append before the
            // capacity cap). Truncate to the official itemCapacity so a
            // loaded world starts bounded and the client never renders a
            // 300-item stack.
            if matches!(tile.block, 259 | 279) {
                if tile.conveyor_items.is_empty() {
                    if !tile.inventory.is_empty() {
                        for &(item, count) in &tile.inventory {
                            for _ in 0..count.min(10) {
                                tile.conveyor_items.push((item, 0.0));
                            }
                        }
                        tile.inventory.clear();
                    } else if tile.stored_item >= 0 && tile.stored_amount > 0 {
                        for _ in 0..tile.stored_amount.min(10) {
                            tile.conveyor_items.push((tile.stored_item, 0.0));
                        }
                    }
                }
                if tile.conveyor_items.len() > 10 {
                    tile.conveyor_items.truncate(10);
                }
                tile.stored_item = tile
                    .conveyor_items
                    .first()
                    .map(|(item, _)| *item)
                    .unwrap_or(-1);
                tile.stored_amount = i32::try_from(tile.conveyor_items.len()).unwrap_or(0);
                if !tile.conveyor_items.is_empty() && tile.stack_link == -1 {
                    tile.stack_link = tile.position;
                }
            }
            if tile.stored_amount == 0 && tile.block != 282 {
                tile.stored_item = -1;
            }
            // Keep a positive residual even when it is below the flow
            // threshold. Clearing the current slot would expose a stale
            // secondary tank in the next pressure or sensor reading.
            if tile.liquid_amount == 0. && tile.liquid_inventory.is_empty() {
                tile.stored_liquid = -1;
            }
            if tile.occupied.is_empty() {
                tile.occupied =
                    block_footprint_in(map_width, map_height, tile.position, tile.block)
                        .unwrap_or_else(|| vec![tile.position]);
            }
            tiles.insert(tile.position, tile);
        } else {
            warn!("Ignored invalid persisted tile at {},{}", x, y);
        }
    }
    info!("Loaded {} persisted dynamic tiles", tiles.len());
    if terrain
        .heat
        .as_ref()
        .is_some_and(|heat| heat.restore(&tiles, within_map).is_none())
    {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "invalid thermal contacts",
        ));
    }
    if !crate::network::economy::grid_order::valid(&terrain.power_order, &tiles) {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "invalid power member order",
        ));
    }
    if terrain
        .building_order
        .as_ref()
        .is_some_and(|order| !crate::network::buildings::activity::checkpoint::valid(order, &tiles))
    {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "invalid building update order",
        ));
    }
    let mut airborne: HashMap<_, _> = falls.iter().map(|f| (f.id, f)).collect();
    if airborne.len() != falls.len()
        || pending_cap_deaths
            .iter()
            .any(|id| airborne.contains_key(id))
    {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "duplicate unit lifecycle record",
        ));
    }
    let mut origins = crate::engine::msav_roundtrip::CoreSpawns::new(source);
    let mut enemy_ids = HashSet::new();
    let mut enemies = Vec::with_capacity(saved_enemies.len());
    for mut enemy in saved_enemies {
        let Some(spec) = enemy_spec(enemy.unit_type) else {
            continue;
        };
        // Validate this carrier and its passengers together. An invalid
        // subtree cannot reserve an ID, or mask a subsequent valid unit.
        let mut candidate_ids = HashSet::new();
        let falling = airborne.get(&enemy.id).is_some_and(|row| row.valid(&enemy));
        let nearby = (-128.0..=(map_width as f32 * 8.0 + 128.0)).contains(&enemy.x)
            && (-128.0..=(map_height as f32 * 8.0 + 128.0)).contains(&enemy.y);
        let valid = (enemy.id > 0 || (falling && enemy.spawned_by_core && enemy.id != 0))
            && candidate_ids.insert(enemy.id)
            && enemy.x.is_finite()
            && enemy.y.is_finite()
            && enemy.rotation.is_finite()
            && enemy.velocity_x.is_finite()
            && enemy.velocity_y.is_finite()
            && enemy.health.is_finite()
            && (falling || (0.0..=spec.health).contains(&enemy.health))
            && valid_unit_shield(&enemy)
            && enemy.elevation.is_finite()
            && (0.0..=1.0).contains(&enemy.elevation)
            && enemy.attack_reload.is_finite()
            && enemy.attack_reload >= 0.0
            && enemy.secondary_attack_reload.is_finite()
            && enemy.secondary_attack_reload >= 0.0
            && enemy.tertiary_attack_reload.is_finite()
            && enemy.tertiary_attack_reload >= 0.0
            && (enemy.status_effect == -1
                || (0..=crate::game::status::STATUS_DYNAMIC).contains(&enemy.status_effect))
            && (enemy.status_duration >= 0.0 && enemy.status_duration.is_finite()
                || infinite_effect(enemy.status_effect, enemy.status_duration, &enemy.statuses))
            && sanitize_unit_payloads(&mut enemy, &mut candidate_ids, 0)
            && candidate_ids.is_disjoint(&enemy_ids);
        let native = valid
            && (!nearby || enemy.entity_class != spec.entity_class)
            && origins.claim(&enemy)?;
        if !valid || (!nearby && !native) {
            warn!("Ignored invalid persisted enemy {}", enemy.id);
            continue;
        }
        if falling {
            airborne.remove(&enemy.id);
        }
        enemy_ids.extend(candidate_ids);
        if !native {
            enemy.entity_class = spec.entity_class;
        }
        enemy.move_speed = spec.speed;
        enemy.attack_damage = spec.attack_damage;
        enemy.attack_reload_time = spec.attack_reload;
        enemy.attack_range = spec.attack_range;
        enemies.push(enemy);
    }
    if !airborne.is_empty() {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "missing or invalid falling aircraft",
        ));
    }
    if !pending_cap_deaths.is_empty() {
        let mut eligible: HashSet<_> = enemies
            .iter()
            .filter(|u| {
                !u.spawned_by_core && crate::game::unit_types::unit_type_use_unit_cap(u.unit_type)
            })
            .map(|u| u.id)
            .collect();
        if !pending_cap_deaths.iter().all(|id| eligible.remove(id)) {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "invalid pending unit removals",
            ));
        }
    }
    info!("Loaded {} persisted enemies", enemies.len());
    let mut player_uuids = HashSet::new();
    let mut players = Vec::with_capacity(saved_players.len());
    let max_core_health = (339..=344)
        .filter_map(crate::game::unit_types::core_block_unit_type)
        .filter_map(crate::game::unit_types::unit_stats)
        .map(|s| s.health)
        .fold(0.0, f32::max);
    let max_hold = (339..=344)
        .filter_map(crate::game::unit_types::core_block_unit_type)
        .map(payload_capacity)
        .fold(0., f32::max);
    for mut player in saved_players {
        let valid = !player.uuid.is_empty()
            && player.uuid.len() <= 256
            && player_uuids.insert(player.uuid.clone())
            && player.x.is_finite()
            && player.y.is_finite()
            && (-128.0..=(map_width as f32 * 8.0 + 128.0)).contains(&player.x)
            && (-128.0..=(map_height as f32 * 8.0 + 128.0)).contains(&player.y)
            && player.flag.is_finite()
            && player.core_kind.is_none_or(|kind| {
                (339..=344).any(|b| crate::game::unit_types::core_block_unit_type(b) == Some(kind))
            })
            && player.health.is_finite()
            && (0.0..=max_core_health).contains(&player.health)
            && player.shield.is_finite()
            && (0.0..=10_000.0).contains(&player.shield)
            && (-1..=crate::game::status::STATUS_DYNAMIC).contains(&player.status_effect)
            && ((0.0..=360_000.0).contains(&player.status_duration)
                || infinite_effect(
                    player.status_effect,
                    player.status_duration,
                    &player.statuses,
                )
                || (player.status_effect == crate::game::status::STATUS_DYNAMIC
                    && player.status_duration == f32::MAX
                    && player.statuses.first().is_some_and(|s| {
                        s.effect == player.status_effect
                            && s.time == f32::MAX
                            && s.dynamic.is_some()
                    })))
            && player.respawn_timer.is_finite()
            && (0.0..=3600.0).contains(&player.respawn_timer);
        if !valid {
            warn!("Ignored invalid persisted player profile");
            continue;
        }
        if player.health <= 0.0 {
            player.dead = true;
        }
        let capacity = player.core_kind.map_or(max_hold, payload_capacity);
        // Keep a valid login profile even when an old save holds invalid cargo.
        if player.dead
            || player.payloads.len() > crate::engine::save_io::MAX_CARRIED_PAYLOADS
            || !player.payloads.iter_mut().all(|payload| {
                matches!(payload, CarriedPayload::Build(_))
                    && sanitize_standalone_payload(payload, player.team)
            })
            || player
                .payloads
                .iter()
                .map(crate::network::economy::payload::payload_used_of)
                .sum::<f32>()
                > capacity + 0.001
        {
            player.payloads.clear();
        }
        if player.status_duration == 0.0 {
            player.status_effect = -1;
            player.statuses.clear();
            crate::network::units::StatusContainer::clear_statuses(&mut player);
        }
        players.push(player);
    }
    info!("Loaded {} persisted player profiles", players.len());
    let building_commands = saved_building_commands
        .into_iter()
        .filter(|command| {
            let x = (command.position >> 16) as i16 as i32;
            let y = command.position as i16 as i32;
            (0..map_width).contains(&x)
                && (0..map_height).contains(&y)
                && command.target_x.is_finite()
                && command.target_y.is_finite()
        })
        .collect();
    let resolve = |payload: &mut CarriedPayload| {
        if payload.resolve_passenger_logic(within_map, &enemy_ids) {
            Ok(())
        } else {
            Err(Error::new(
                ErrorKind::InvalidData,
                "invalid passenger controller",
            ))
        }
    };
    for payload in enemies
        .iter_mut()
        .flat_map(|u| &mut u.payloads)
        .chain(players.iter_mut().flat_map(|p| &mut p.payloads))
    {
        resolve(payload)?;
    }
    // Orders also belong to units held by buildings, not just live entities.
    let mut ordered_unit_ids = enemy_ids.clone();
    for mut tile in tiles.iter_mut() {
        if let Some(payload) = tile.payload.as_deref_mut() {
            resolve(payload)?;
        }
        if let Some(CarriedPayload::Unit(unit)) = tile.payload.as_deref() {
            ordered_unit_ids.insert(unit.id);
            let mut unit = unit.clone();
            sanitize_unit_payloads(&mut unit, &mut ordered_unit_ids, 1);
        }
    }
    let valid_target = |kind: u8, id: i32| {
        kind <= 2 || kind == UnitOrderTarget::RETIRED_BUILDING && within_map(id)
    };
    let unit_orders: Vec<_> = saved_unit_orders
        .into_iter()
        .filter(|order| {
            order.unit_id > 0
                && ordered_unit_ids.contains(&order.unit_id)
                && order.command <= 9
                && order.stances & !((1_u32 << 30) - 1) == 0
                && order.payload_cooldown.is_finite()
                && (0.0..=60.0).contains(&order.payload_cooldown)
                && valid_target(order.target_kind, order.target_id)
                && order.queue.len() <= 100
                && order.queue.iter().all(|target| {
                    valid_target(target.kind, target.id)
                        && target.id >= -1
                        && target.x.is_finite()
                        && target.y.is_finite()
                })
                && match (order.target_x, order.target_y) {
                    (None, None) => true,
                    (Some(x), Some(y)) => x.is_finite() && y.is_finite(),
                    _ => false,
                }
        })
        .collect();
    restore_legacy_commands(bytes, &mut enemies, &unit_orders)?;
    if let Some(saved) = &combat {
        saved.validate_world(
            &enemies,
            &unit_orders,
            driver_bolts.len(),
            &tiles,
            (map_width, map_height),
        )?;
    }
    // Team IDs are unsigned bytes. Crux and custom teams can own live
    // cores and items even when the map uses a different wave team.
    let mut centers = HashSet::new();
    let team_cores: Vec<PersistedTeamCore> = saved_team_cores
        .into_iter()
        .filter(|core| {
            (core.position >> 16) >= 0
                && core.position as i16 as i32 >= 0
                && ((core.position >> 16) as i16 as i32) < map_width
                && (core.position as i16 as i32) < map_height
                && (339..=344).contains(&core.block)
                && core.health.is_finite()
                && (0.0..=core.max_health).contains(&core.health)
                && core.max_health.is_finite()
                && core.max_health > 0.0
                && core.max_health <= crate::game::content::block_health(core.block)
                && centers.insert(core.position)
        })
        .collect();
    // The legacy core_items field owns sharded inventory exclusively.
    let team_items: Vec<PersistedTeamItems> = saved_team_items
        .into_iter()
        .filter(|entry| {
            entry.team != 1
                && entry.items.len() <= 256
                && entry.items.iter().all(|amount| *amount >= 0)
        })
        .collect();
    Ok(LoadedWorld {
        tiles,
        core_items,
        wave,
        wave_time,
        core_health,
        enemies,
        base_building_health,
        players,
        building_commands,
        unit_orders,
        assembler_drones,
        map_name,
        team_build_plans,
        team_cores,
        core_team_order,
        team_items,
        simulation_time: saved_simulation_time,
        logic_flags: saved_logic_flags,
        game_stats: saved_game_stats,
        puddles: saved_puddles,
        fires: saved_fires,
        weather: saved_weather,
        falls,
        pending_cap_deaths,
        driver_bolts,
        launches,
        entity_groups,
        combat,
        logic_random: saved_random,
        terrain_seed,
        map_start,
        campaign: saved_campaign,
        rules_json: saved_rules_json,
        static_fog,
        markers,
        terrain,
    })
}

pub(crate) fn sanitize_standalone_payload(payload: &mut CarriedPayload, team: u8) -> bool {
    validate_cargo(payload, team, None)
}

fn validate_cargo(payload: &mut CarriedPayload, team: u8, block: Option<i16>) -> bool {
    match payload {
        CarriedPayload::Unit(unit) => {
            let Some(spec) = enemy_spec(unit.unit_type) else {
                return false;
            };
            let mut ids = HashSet::new();
            // Cruxscape contains a historical Crawler with 200 HP inside
            // a reconstructor. Reading a payload does not heal or clamp it.
            let max_health = if block == Some(380) && unit.unit_type == CRAWLER.unit_type {
                200.
            } else {
                spec.health
            };
            if unit.id <= 0
                || !ids.insert(unit.id)
                || unit.team != team
                || !unit.health.is_finite()
                || (!(0.0..=max_health).contains(&unit.health) && !unit.has_saved_descent())
                || !sanitize_unit_payloads(unit, &mut ids, 1)
            {
                return false;
            }
            unit.entity_class = spec.entity_class;
            unit.move_speed = spec.speed;
            unit.attack_damage = spec.attack_damage;
            unit.attack_reload_time = spec.attack_reload;
            unit.attack_range = spec.attack_range;
            true
        }
        CarriedPayload::Build(build) => {
            build.tile.team == team
                && build.tile.block > 0
                && build.sync.len() <= 32 * 1024
                && build.version <= 32
        }
    }
}

/// A force field stores its cooldown and excess damage in the unit's
/// shield. Directional arcs keep that debt in their own ability slot.
fn valid_unit_shield(unit: &EnemyUnit) -> bool {
    let lower = if crate::game::abilities::barrier(unit.unit_type).is_some_and(|b| b.sides > 0) {
        -1_000_000.
    } else {
        0.
    };
    (lower..=1_000_000.).contains(&unit.shield)
}

pub(crate) fn sanitize_unit_payloads(
    unit: &mut EnemyUnit,
    ids: &mut HashSet<i32>,
    depth: u8,
) -> bool {
    if unit.missile_intent.is_some_and(|intent| {
        unit.entity_class != 39
            || unit.missile_shooter.is_some() == unit.missile_source_position.is_some()
            || !intent.aim.0.is_finite()
            || !intent.aim.1.is_finite()
    }) || !unit.valid_missile_clock()
        || !unit.valid_activity(depth > 0)
    {
        return false;
    }
    if depth >= 4 || unit.payloads.len() > crate::engine::save_io::MAX_CARRIED_PAYLOADS {
        return unit.payloads.is_empty();
    }
    if !unit.payloads.is_empty() && payload_capacity(unit.unit_type) <= 0.0 {
        return false;
    }
    let mut used = 0.0;
    for payload in &mut unit.payloads {
        let CarriedPayload::Unit(payload) = payload else {
            let CarriedPayload::Build(build) = payload else {
                unreachable!();
            };
            let size = crate::game::content::block_size(build.tile.block);
            used += f32::from(size * 8).powi(2);
            if build.tile.team != unit.team
                || build.tile.block <= 0
                || build.sync.len() > 32 * 1024
                || build.version > 32
            {
                return false;
            }
            continue;
        };
        let Some(spec) = enemy_spec(payload.unit_type) else {
            return false;
        };
        used += unit_cargo_area(payload.unit_type);
        // SpawnGroup creates cargo before it joins Groups.unit. These
        // bodies have ID zero until they are dropped. Picked up units
        // already have real IDs and must remain unique.
        if payload.id < 0
            || payload.id > 0 && !ids.insert(payload.id)
            || payload.team != unit.team
            || !payload.x.is_finite()
            || !payload.y.is_finite()
            || !payload.rotation.is_finite()
            || !payload.health.is_finite()
            || (!(0.0..=spec.health).contains(&payload.health) && !payload.has_saved_descent())
            || !valid_unit_shield(payload)
            || !payload.elevation.is_finite()
            || !(0.0..=1.0).contains(&payload.elevation)
            || !sanitize_unit_payloads(payload, ids, depth + 1)
        {
            return false;
        }
        payload.entity_class = spec.entity_class;
        payload.move_speed = spec.speed;
        payload.attack_damage = spec.attack_damage;
        payload.attack_reload_time = spec.attack_reload;
        payload.attack_range = spec.attack_range;
    }
    used <= payload_capacity(unit.unit_type) + 0.001
}

/// Snapshot ordering can refer only to bodies which are actually
/// persisted. A player's profile does not keep a live player or hull.
fn group_members(saved: &PersistedWorld) -> HashSet<crate::state::strategy::sync::Member> {
    use crate::state::strategy::sync::Member;
    saved
        .enemies
        .iter()
        .map(|u| Member::Unit(u.id))
        .chain(saved.puddles.iter().map(|p| Member::Puddle(p.entity_id)))
        .chain(saved.fires.iter().map(|(_, f)| Member::Fire(f.entity_id)))
        .chain(
            saved
                .weather
                .iter()
                .flat_map(|s| s.entries.iter())
                .map(|e| Member::Weather(e.entity_id)),
        )
        .chain(saved.launches.iter().map(|f| Member::Launch(f.id)))
        .collect()
}

pub trait CorePersistenceSource {
    fn live_world(&self) -> Option<&DynamicWorld> {
        None
    }
    fn unit_order(&self) -> Option<Vec<i32>> {
        None
    }
    fn driver_bolts(&self) -> Vec<crate::network::combat::bolts::Saved> {
        Vec::new()
    }
    fn marker_data(&self) -> Option<Vec<u8>> {
        None
    }
    fn exploration(&self) -> Option<Vec<u8>> {
        None
    }
    fn snapshot(&self) -> Vec<PersistedTeamCore>;
    fn team_order(&self) -> Option<Vec<u8>> {
        None
    }
}

impl CorePersistenceSource for &DynamicWorld {
    fn live_world(&self) -> Option<&DynamicWorld> {
        Some(self)
    }
    fn unit_order(&self) -> Option<Vec<i32>> {
        Some(self.unit_group_order.lock().snapshot())
    }
    fn driver_bolts(&self) -> Vec<crate::network::combat::bolts::Saved> {
        crate::network::combat::bolts::capture(self)
    }
    fn marker_data(&self) -> Option<Vec<u8>> {
        self.strategy.markers.read().as_ref().map(|m| m.encode())
    }
    fn exploration(&self) -> Option<Vec<u8>> {
        crate::network::fog::capture(self, &self.wave_rules.read()).unwrap_or_else(|e| {
            tracing::warn!("Could not serialize static fog: {e}");
            None
        })
    }
    fn snapshot(&self) -> Vec<PersistedTeamCore> {
        (&self.cores, &self.team_core_lists).snapshot()
    }

    fn team_order(&self) -> Option<Vec<u8>> {
        Some(self.strategy.core_order.snapshot())
    }
}

impl CorePersistenceSource for &DashMap<u8, TeamCore> {
    fn snapshot(&self) -> Vec<PersistedTeamCore> {
        self.iter()
            .map(|entry| PersistedTeamCore {
                team: *entry.key(),
                position: entry.value().position,
                block: entry.value().block,
                health: entry.value().health,
                max_health: entry.value().max_health,
            })
            .collect()
    }
}

impl CorePersistenceSource for (&DashMap<u8, TeamCore>, &DashMap<u8, Vec<TeamCore>>) {
    fn snapshot(&self) -> Vec<PersistedTeamCore> {
        let mut result = Vec::new();
        for entry in self.1.iter() {
            result.extend(entry.value().iter().map(|core| PersistedTeamCore {
                team: *entry.key(),
                position: core.position,
                block: core.block,
                health: core.health,
                max_health: core.max_health,
            }));
        }
        // Some legacy or partially migrated teams have no list yet.
        result.extend(
            self.0
                .snapshot()
                .into_iter()
                .filter(|row| !self.1.contains_key(&row.team)),
        );
        result
    }
}

/// P0-8: snapshots the live world into a serializable `PersistedWorld`
/// WITHOUT doing any I/O. The snapshot is consistent (callers hold the
/// world lock) and cheap enough to build on the tick; the actual serialize/
/// write/fsync runs on the persistence worker thread.
#[allow(clippy::too_many_arguments)]
pub fn snapshot_persisted_world(
    tiles: &DashMap<i32, DynamicTile>,
    state: &GameState,
    enemies: &DashMap<i32, EnemyUnit>,
    base_buildings: &DashMap<i32, BaseBuildingState>,
    player_profiles: &DashMap<String, PlayerCombatState>,
    building_commands: &DashMap<i32, BuildingCommand>,
    unit_orders: &DashMap<i32, UnitOrder>,
    team_build_plans: &crate::engine::typeio::TeamBlocks,
    cores: impl CorePersistenceSource,
    logic_flags: &DashMap<String, f64>,
    puddles: &crate::network::buildings::puddles::PuddleSystem,
    rules_json: String,
) -> PersistedWorld {
    let mut snapshot: Vec<_> = tiles.iter().map(|tile| tile.value().clone()).collect();
    snapshot.sort_unstable_by_key(|tile| tile.position);
    // Startup registers the units in file order. The group swaps its last
    // member into a removed slot, so sorting by ID changes targeting ties.
    let order = cores.unit_order().unwrap_or_default();
    let mut falls = Vec::new();
    let enemy_snapshot =
        crate::network::combat::saved_bodies(state, enemies, order, Some(&mut falls), Vec::new());
    let mut base_building_health: Vec<_> = base_buildings
        .iter()
        .filter_map(|building| {
            let maximum = crate::game::content::block_health(building.block);
            (building.health < maximum).then_some(PersistedBaseBuildingHealth {
                position: building.position,
                health: building.health,
            })
        })
        .collect();
    base_building_health.sort_unstable_by_key(|building| building.position);
    let mut players: Vec<_> = player_profiles
        .iter()
        .map(|player| player.value().clone())
        .collect();
    players.sort_unstable_by(|left, right| left.uuid.cmp(&right.uuid));
    let mut building_command_snapshot: Vec<_> = building_commands
        .iter()
        .map(|command| command.value().clone())
        .collect();
    building_command_snapshot.sort_unstable_by_key(|command| command.position);
    let mut unit_order_snapshot: Vec<_> = unit_orders
        .iter()
        .map(|order| order.value().clone())
        .collect();
    unit_order_snapshot.sort_unstable_by_key(|order| order.unit_id);
    let mut team_cores = cores.snapshot();
    // Equal teams retain registration order, even for many-core maps.
    team_cores.sort_by_key(|core| core.team);
    // Per-team item inventories (revision 11): team 1 stays in the legacy
    // `core_items` field above; every other team is snapshotted here. Sorted
    // snapshot first, no DashMap guards held on the serialized data.
    let owners: Vec<_> = state.team_items.iter().map(|entry| *entry.key()).collect();
    let mut team_items: Vec<PersistedTeamItems> = owners
        .into_iter()
        .filter(|&team| team != 1)
        .map(|team| PersistedTeamItems {
            team,
            items: crate::network::economy::inventory::items_for_owner(state, team),
        })
        .collect();
    team_items.sort_unstable_by_key(|entry| entry.team);
    let mut logic_flags: Vec<_> = logic_flags
        .iter()
        .map(|entry| (entry.key().clone(), *entry.value()))
        .collect();
    logic_flags.sort_by(|left, right| left.0.cmp(&right.0));
    // Authoritative puddles (revision 14, round 73): sorted snapshot, no
    // DashMap guards held on the serialized data.
    let mut puddle_snapshot: Vec<PersistedPuddle> = puddles
        .puddles
        .iter()
        .map(|entry| PersistedPuddle {
            center: Some(entry.value().center),
            position: *entry.key(),
            liquid: entry.value().liquid,
            amount: entry.value().amount,
            entity_id: entry.value().entity_id,
        })
        .collect();
    puddle_snapshot.sort_unstable_by_key(|puddle| puddle.position);
    let mut assembler_drones: Vec<_> = state
        .extras
        .assembler_drones
        .lock()
        .iter()
        .map(|(pos, bind)| (*pos, bind.clone()))
        .collect();
    assembler_drones.sort_unstable_by_key(|(position, _)| *position);
    let clock = state.simulation_time.snapshot();
    let campaign = state.extras.campaign.lock().clone();
    let mut combat = crate::network::combat::checkpoint::Saved::capture(
        state,
        &enemy_snapshot,
        &unit_order_snapshot,
        tiles,
    );
    let driver_bolts = match cores.live_world() {
        Some(w) => combat.capture_world(w, &enemy_snapshot),
        None => cores.driver_bolts(),
    };
    let mut terrain = TerrainEdits::capture(state);
    if let Some(w) = cores.live_world() {
        terrain.heat = w.strategy.heat.lock().save(&snapshot);
        terrain.power_order = crate::network::economy::grid_order::capture(w, &snapshot);
        terrain.building_order =
            crate::network::buildings::activity::checkpoint::capture(state, &snapshot);
        if let Some(sites) = w.strategy.target_sites.read().as_ref() {
            terrain.site_order = sites.snapshot();
        }
        let metals = w.strategy.capture_floors.load(Ordering::Relaxed);
        if metals != 0 || !terrain.floors.is_empty() {
            terrain.indexed_metals = Some(metals);
        }
        if !terrain.overlays.is_empty() {
            let order = w.enemy_spawns.read();
            if !order.is_sorted_by_key(|&(x, y)| (y, x)) {
                terrain.spawn_order = order.clone();
            }
        }
    }
    let map_start = state
        .extras
        .map_base
        .lock()
        .map(|base| crate::state::game_state::MapStart {
            base,
            mode: *state.mode.read(),
        });
    let mut saved = PersistedWorld {
        version: 15,
        map_name: state.map_name.read().clone(),
        tiles: snapshot,
        core_items: state.core_items.read().clone(),
        wave: state.wave.load(Ordering::Relaxed),
        wave_time: *state.wave_time.read(),
        core_health: *state.core_health.read(),
        // Game-over is intentionally NOT persisted (ephemeral runtime
        // state, official server behavior): a restart boots a live game.
        combat: Some(combat),
        enemies: enemy_snapshot,
        base_building_health,
        players,
        building_commands: building_command_snapshot,
        unit_orders: unit_order_snapshot,
        assembler_drones,
        team_build_plans: team_build_plans.clone(),
        core_team_order: cores.team_order(),
        team_cores,
        team_items,
        simulation_time: clock.tick,
        timer_time: (clock.timers < clock.tick).then_some(clock.timers),
        carried_timer_time: (clock.timers > clock.tick).then_some(clock.timers),
        logic_flags,
        game_stats: state.game_stats.read().clone(),
        puddles: puddle_snapshot,
        fires: puddles.fire_snapshot(),
        weather: Some(state.extras.weather.read().clone()),
        falls,
        pending_cap_deaths: state.extras.pending_cap_deaths.lock().clone(),
        driver_bolts,
        launches: state.extras.launches.lock().clone(),
        entity_groups: None,
        logic_random: Some(state.extras.rand_seeds()),
        terrain_seed: *state.extras.terrain_seed.lock(),
        map_start,
        campaign,
        static_fog: cores.exploration(),
        markers: cores.marker_data(),
        terrain,
        rules_json,
    };
    if let Some(w) = cores.live_world() {
        saved.entity_groups = Some(w.strategy.synced.checkpoint(
            &group_members(&saved),
            w.next_enemy_id.load(Ordering::Relaxed),
        ));
    }
    saved
}

/// P0-8: durable atomic persistence of a world snapshot: serialize to a
/// unique temp file, `fsync` the file, atomically rename it over the target
/// and `fsync` the parent directory so the rename itself survives a crash.
/// Returns the number of bytes written (diagnostics/tests).
pub fn persist_world_sync(path: &Path, saved: &PersistedWorld) -> std::io::Result<u64> {
    persist_checked(path, saved, None)
}

struct SavePermit {
    epoch: Arc<parking_lot::Mutex<Option<u64>>>,
    captured: Option<u64>,
}

impl SavePermit {
    fn new(state: &GameState) -> Self {
        let epoch = state.extras.save_epoch.clone();
        let captured = *epoch.lock();
        Self { epoch, captured }
    }
}

// Keep the read and commit limits together. In particular, profiles are a
// history of visitors across map changes, independent of the online limit.
fn check_checkpoint_limits(saved: &PersistedWorld) -> std::io::Result<()> {
    use crate::{network::units::rules::objectives::MAX_FLAGS, state::MAX_WORLD_ENTITIES};
    for (count, limit, name) in [
        (saved.enemies.len(), MAX_WORLD_ENTITIES, "enemies"),
        (saved.players.len(), MAX_WORLD_ENTITIES, "player profiles"),
        (saved.launches.len(), MAX_WORLD_ENTITIES, "launches"),
        (saved.fires.len(), 65_536, "fires"),
        (saved.puddles.len(), 65_536, "puddles"),
        (saved.logic_flags.len(), MAX_FLAGS, "logic flags"),
        (saved.rules_json.len(), 1_048_576, "rule bytes"),
    ] {
        if count > limit {
            return Err(Error::new(
                ErrorKind::InvalidData,
                format!("too many persisted {name} ({count}, limit {limit})"),
            ));
        }
    }
    Ok(())
}

fn persist_checked(
    path: &Path,
    saved: &PersistedWorld,
    permit: Option<&SavePermit>,
) -> std::io::Result<u64> {
    check_checkpoint_limits(saved)?;
    // The periodic checkpoint can contain tens of thousands of tiles.
    // Preserve the schema and atomic write path without indenting each field.
    let bytes = serde_json::to_vec(saved).map_err(Error::other)?;
    write_atomic(path, &bytes, permit)
}

fn write_atomic(path: &Path, bytes: &[u8], permit: Option<&SavePermit>) -> std::io::Result<u64> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    // Unique temp name per call (process + atomic counter): parallel tests
    // and concurrent saves never collide on a shared .tmp file, so the
    // rename stays atomic (persist_tiles is called without the world lock
    // from finish_pending_build/finish_pending_break).
    static TMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let unique = format!(
        "{}.tmp{}-{}",
        path.file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_default(),
        std::process::id(),
        TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let temporary = path.with_file_name(unique);
    let mut file = std::fs::File::create_new(&temporary)?;
    let result = std::io::Write::write_all(&mut file, bytes).and_then(|()| file.sync_all());
    drop(file);
    // Only the final rename is serialized with a reload. Serialization,
    // writing and fsync stay off the tick even on a slow disk.
    if let Err(err) = result.and_then(|()| {
        if let Some(permit) = permit {
            let current = permit.epoch.lock();
            if current.is_none() || *current != permit.captured {
                return Err(Error::new(
                    ErrorKind::Interrupted,
                    "checkpoint belongs to a previous world",
                ));
            }
            return std::fs::rename(&temporary, path);
        }
        std::fs::rename(&temporary, path)
    }) {
        let _ = std::fs::remove_file(&temporary);
        return Err(err);
    }
    // ...and flush the directory entry after it (Unix). Best-effort on
    // platforms without directory fsync.
    #[cfg(unix)]
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        if let Ok(directory) = std::fs::File::open(parent) {
            let _ = directory.sync_all();
        }
    }
    Ok(bytes.len() as u64)
}

/// P0-8: one persistence job handed to the worker thread: a fully
/// snapshotted world plus the destination path.
pub struct PersistJob {
    pub path: PathBuf,
    pub world: PersistedWorld,
}

enum Snapshot {
    Checkpoint(Box<PersistedWorld>),
    Native(autosave::Archive),
}

pub(crate) struct ScheduledSave {
    path: PathBuf,
    data: Snapshot,
    permit: Option<SavePermit>,
}

impl ScheduledSave {
    fn write(&self) -> std::io::Result<u64> {
        let permit = self.permit.as_ref();
        match &self.data {
            Snapshot::Checkpoint(saved) => persist_checked(&self.path, saved, permit),
            Snapshot::Native(archive) => archive.write(&self.path, permit),
        }
    }
}

impl PersistJob {
    pub(crate) fn capture(world: &DynamicWorld, path: PathBuf) -> ScheduledSave {
        let _guard = world.persistence_lock.lock();
        let permit = Some(SavePermit::new(&world.game_state));
        let saved = snapshot_persisted_world(
            &world.tiles,
            &world.game_state,
            &world.enemies,
            &world.base_buildings,
            &world.player_profiles,
            &world.building_commands,
            &world.unit_orders,
            &world.team_build_plans.read(),
            world,
            &world.logic_flags,
            &world.puddles,
            checkpoint_rules_json(world),
        );
        ScheduledSave {
            path,
            data: Snapshot::Checkpoint(Box::new(saved)),
            permit,
        }
    }
}

/// P0-8: dedicated persistence worker that keeps serialization and file I/O
/// OFF the world tick. Snapshots are built on the tick (consistent, under
/// the world lock) and submitted here; the single worker serializes writes
/// so the last submitted snapshot always wins and the target file is never
/// written concurrently. The worker is detached: a failed save logs a
/// warning and the next periodic save retries.
pub struct PersistenceWorker {
    // No more than one full native export can wait behind a slow disk.
    native_slot: Arc<()>,
    sender: std::sync::mpsc::Sender<(ScheduledSave, Option<ShutdownReply>)>,
}

impl PersistenceWorker {
    pub fn spawn() -> Self {
        let (sender, receiver) =
            std::sync::mpsc::channel::<(ScheduledSave, Option<ShutdownReply>)>();
        std::thread::Builder::new()
            .name("persistence-worker".into())
            .spawn(move || {
                while let Ok((scheduled, completion)) = receiver.recv() {
                    let result = scheduled.write();
                    if let Some(reply) = completion {
                        let _ = reply.send(result);
                    } else if let Err(err) = result {
                        if err.kind() == ErrorKind::Interrupted {
                            debug!("Superseded checkpoint for {}", scheduled.path.display());
                            continue;
                        }
                        warn!(
                            "Persistence worker could not save {}: {}",
                            scheduled.path.display(),
                            err
                        );
                    }
                }
            })
            .expect("persistence worker thread spawns");
        PersistenceWorker {
            sender,
            native_slot: Arc::new(()),
        }
    }

    /// Submits a snapshot for durable persistence. Returns false when the
    /// worker has stopped (channel closed); the caller logs and retries.
    pub fn submit(&self, job: PersistJob) -> bool {
        self.submit_snapshot(ScheduledSave {
            path: job.path,
            data: Snapshot::Checkpoint(Box::new(job.world)),
            permit: None,
        })
    }

    pub(crate) fn submit_snapshot(&self, job: ScheduledSave) -> bool {
        self.sender.send((job, None)).is_ok()
    }

    /// The writer owns the acknowledgement. Older queued saves complete
    /// first and consuming the worker prevents any later submission.
    pub(crate) fn finish(self, job: ScheduledSave, reply: ShutdownReply) {
        let _ = self.sender.send((job, Some(reply)));
    }
}

/// P0-8: synchronous convenience API (tests + runtime commands): snapshot
/// the world and durably persist it on the calling thread.
#[allow(clippy::too_many_arguments)]
pub fn persist_tiles(
    path: &Path,
    tiles: &DashMap<i32, DynamicTile>,
    state: &GameState,
    enemies: &DashMap<i32, EnemyUnit>,
    base_buildings: &DashMap<i32, BaseBuildingState>,
    player_profiles: &DashMap<String, PlayerCombatState>,
    building_commands: &DashMap<i32, BuildingCommand>,
    unit_orders: &DashMap<i32, UnitOrder>,
    team_build_plans: &crate::engine::typeio::TeamBlocks,
    cores: impl CorePersistenceSource,
    logic_flags: &DashMap<String, f64>,
    puddles: &crate::network::buildings::puddles::PuddleSystem,
    rules_json: String,
) -> std::io::Result<()> {
    let permit = SavePermit::new(state);
    let saved = snapshot_persisted_world(
        tiles,
        state,
        enemies,
        base_buildings,
        player_profiles,
        building_commands,
        unit_orders,
        team_build_plans,
        cores,
        logic_flags,
        puddles,
        rules_json,
    );
    persist_checked(path, &saved, Some(&permit)).map(|_| ())
}

pub(crate) fn valid_build_position(world: &DynamicWorld, position: i32) -> bool {
    // Round 74e: the official NetServer.clientSnapshot accepts the WHOLE
    // synced plan queue with NO distance validation (the client can place
    // anywhere it can see). The legacy BUILD_RANGE gate (220 u = 27.5
    // tiles from the snapshot position) silently rejected far plans, so a
    // long conveyor line placed across the map left the far end as ghosts
    // forever — "a veces sí a veces no" depending on distance. Precedent:
    // round 72j removed the same gate from tileConfig/rotateBlock.
    let x = (position >> 16) as i16 as i32;
    let y = position as i16 as i32;
    x >= 0 && y >= 0 && x < world.width && y < world.height
}

pub(crate) fn encode_construct_finish(
    builder: impl Into<BuilderRef>,
    plan: &BuildPlan,
    rotation: u8,
    team: u8,
) -> std::io::Result<Vec<u8>> {
    encode_construct_finish_for_unit(
        builder,
        plan.position,
        plan.block,
        rotation,
        team,
        &plan.config,
    )
}

/// A restored job or historical building has no living author. TypeIO
/// reserves a complete five-byte null reference for that case.
pub(crate) fn write_builder_ref(
    payload: &mut Vec<u8>,
    unit: impl Into<BuilderRef>,
) -> std::io::Result<()> {
    use crate::network::codec::Writes;
    let (kind, id) = match unit.into() {
        BuilderRef::None => (0, 0),
        BuilderRef::Building(pos) => (1, pos),
        BuilderRef::Unit(id) => (2, id),
    };
    payload.write_b(kind)?;
    payload.write_i(id)
}

pub(crate) fn encode_construct_finish_for_unit(
    unit_id: impl Into<BuilderRef>,
    position: i32,
    block: i16,
    rotation: u8,
    team: u8,
    config: &[u8],
) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::Writes;
    let mut payload = Vec::new();
    payload.write_i(position)?;
    payload.write_s(block)?;
    write_builder_ref(&mut payload, unit_id)?;
    payload.write_b(rotation)?;
    payload.write_b(team)?;
    payload.extend_from_slice(&outbound_typeio_object(config));
    Ok(payload)
}

/// Returns exactly one structurally valid `TypeIO.writeObject` value for an
/// outbound packet field.
///
/// Runtime `DynamicTile::config` predates the strict TypeIO codec and can also
/// contain a decoded building tail or a private suffix used by the simulation.
/// Forwarding that blob verbatim lets the desktop interpret its first byte as
/// an object tag; e.g. a map tail beginning with 127 crashed build 158.1 in
/// `ConstructFinishCallPacket.handled`. Keep the first validated object (which
/// strips private suffixes) and encode null for empty/legacy-invalid state.
/// This compatibility boundary must never emit an unvalidated object tag.
pub(crate) fn outbound_typeio_object(config: &[u8]) -> Vec<u8> {
    let mut input = std::io::Cursor::new(config);
    read_typeio_object_raw(&mut input).unwrap_or_else(|_| vec![0])
}

pub fn decode_typeio_string(payload: &[u8]) -> std::io::Result<String> {
    use crate::network::codec::Reads;
    let mut cursor = std::io::Cursor::new(payload);
    cursor
        .read_typeio_string()?
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "null chat message"))
}

pub fn encode_typeio_string(value: &str) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::Writes;
    let mut payload = Vec::new();
    payload.write_typeio_string(Some(value))?;
    Ok(payload)
}
