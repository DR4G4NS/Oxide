//! Map hosting, wave-rules/mode overrides, host-map and game-over. The
//! listener adapter re-exports these through crate::network::listener::*.

use crate::network::world::*;
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Error, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

/// Builds a fresh `DynamicWorld` from a validated network-world template
/// (either the embedded 158.1 template or one produced by
/// `replace_map_from_msav`). The world starts empty: no dynamic tiles,
/// enemies, players or build progress; team build plans and the base-map
/// layout (blocks, floors, overlays, spawns, core, base buildings) come from
/// the template. `map_name` becomes the identity persisted in saves.
/// Official WaveSpawner (Attack): the enemy (waveTeam) cores are ground
/// spawn points. Merges their positions into the overlay spawn list.
use crate::network::buildings::snapshot::*;
use crate::network::codec::Writes;
use crate::network::economy::*;
use crate::network::protocol::*;
use crate::network::units::*;
use crate::state::game_state::{GameMode, GameState};
use dashmap::DashMap;
use tracing::{debug, info, warn};

use crate::network::decoders::read_typeio_object_raw;
use crate::network::outbound::enqueue_outbound;
use crate::network::session::world_stream_frames;
use crate::network::wire::encode::frame_generated_packet;
use crate::network::wire::persistence::{encode_typeio_string, persist_tiles};
use crate::network::world::core_world_for_team;

use crate::network::buildings::construction::{block_footprint_in, project_world};
pub(crate) fn extend_attack_spawns(
    spawns: &mut Vec<(i16, i16)>,
    buildings: &[crate::engine::world_stream::NetworkBuilding],
) {
    for building in buildings {
        if building.team == 2 && (339..=344).contains(&building.block) {
            let spawn = ((building.position >> 16) as i16, building.position as i16);
            if !spawns.contains(&spawn) {
                spawns.push(spawn);
            }
        }
    }
}

pub(crate) fn extend_attack_spawns_for_team(
    spawns: &mut Vec<(i16, i16)>,
    buildings: &[crate::engine::world_stream::NetworkBuilding],
    wave_team: u8,
) {
    for building in buildings {
        if building.team == wave_team && (339..=344).contains(&building.block) {
            let spawn = ((building.position >> 16) as i16, building.position as i16);
            if !spawns.contains(&spawn) {
                spawns.push(spawn);
            }
        }
    }
}

pub(crate) fn network_building_tile(
    building: &crate::engine::world_stream::NetworkBuilding,
    occupied: Vec<i32>,
) -> DynamicTile {
    network_building_state(building, occupied).0
}

fn network_building_state(
    building: &crate::engine::world_stream::NetworkBuilding,
    occupied: Vec<i32>,
) -> (
    DynamicTile,
    Option<crate::network::buildings::unit_block::UnitBlockLinks>,
) {
    let (stored_liquid, liquid_amount) =
        crate::network::buildings::base::read_current_liquid(&building.liquids)
            .unwrap_or((-1, 0.0));
    let mut tile = DynamicTile {
        logic_control: None,
        payload_inventory: Vec::new(),
        position: building.position,
        block: building.block,
        rotation: building.rotation,
        team: building.team,
        config: {
            // P1: the map's raw Building tail is config ONLY when it is a
            // structurally valid TypeIO object that consumes the whole
            // buffer (PROTOCOL-RULES rule 5/16: config, Building tail and
            // private metadata are different domains). Legacy tails that do
            // not parse as TypeIO stay out of config instead of leaking raw
            // bytes into snapshots/serializers.
            let mut tail_cursor = std::io::Cursor::new(building.extra_data.as_slice());
            match read_typeio_object_raw(&mut tail_cursor)
                .ok()
                .filter(|_| tail_cursor.position() == building.extra_data.len() as u64)
            {
                Some(object) => object,
                None => {
                    if !building.extra_data.is_empty() {
                        debug!(
                            "map building at {} has a non-TypeIO tail ({} bytes); not treated as config",
                            building.position,
                            building.extra_data.len()
                        );
                    }
                    vec![0]
                }
            }
        },
        enabled: building.enabled,
        message: None,
        occupied,
        stored_item: -1,
        stored_amount: 0,
        production_progress: 0.0,
        transport_progress: 0.0,
        ammo_units: 0.0,
        inventory: building.inventory.clone(),
        power_stored: building.power_status,
        power_links: building.power_links.clone(),
        liquid_inventory: building.liquids.clone(),
        stored_liquid,
        liquid_amount,
        output_liquid_amount: 0.0,
        junction_items: Vec::new(),
        mass_driver_incoming: Vec::new(),
        mass_driver_rotation: 90.0,
        mass_driver_waiting: Vec::new(),
        payload: None,
        payload_progress: 0.0,
        payload_rotation: 0.0,
        payload_accum: Vec::new(),
        health: building.health,
        door_open: false,
        shield: crate::game::content::block_stats(building.block).shield_health,
        light_color: crate::network::world::default_light_color(),
        modifiers: building.modifiers,
        building_data: None,
        memory: Vec::new(),
        duct_rec_dir: 0,
        unloader_offset: 0,
        conveyor_items: Vec::new(),
        turret: None,
        factory_command: None,
        stack_state: 0,
        stack_link: -1,
        stack_cooldown: 0.0,
        generation: 0,
    };
    crate::network::buildings::base::read_battery(&mut tile, building.power_status);
    if matches!(tile.block, 377..=383 | 386..=396) {
        let mut decoded = tile.clone();
        match crate::network::buildings::unit_block::read_tail(&mut decoded, &building.extra_data) {
            Ok(links) => return (decoded, Some(links)),
            Err(err) => warn!(
                "Ignored invalid unit building data at {}: {}",
                tile.position, err
            ),
        }
    } else if let Err(err) = crate::engine::save_io::apply_msav_building_tail_revision(
        &mut tile,
        &building.extra_data,
        building.revision,
    ) {
        warn!(
            "Ignored invalid building data at {}: {}",
            tile.position, err
        );
    }
    if tile.block == 416 {
        let links = crate::network::buildings::unit_block::UnitBlockLinks::from_source(&tile);
        return (tile, links);
    }
    crate::network::buildings::distribution::restore_inventory(&mut tile);
    (tile, None)
}

pub fn fresh_world_from_template(
    state: &GameState,
    network_template: Vec<u8>,
    map_name: String,
    save_path: PathBuf,
) -> std::io::Result<DynamicWorld> {
    let mode = *state.mode.read();
    fresh_world_from_template_for_mode(state, network_template, map_name, save_path, mode)
}

/// Persisted global rules are applied after map and Gamemode defaults.
pub(crate) fn apply_global_rules(
    rules: &mut WaveRules,
    admin: &crate::state::administration::Administration,
) {
    for (key, value) in admin.rules_overrides_snapshot() {
        if let Err(error) = rules.set_global_rule(&key, &value) {
            warn!("Ignored global rule '{key}': {error}");
        }
    }
}

pub(crate) fn apply_wave_rules_overrides(
    world: &DynamicWorld,
    admin: &crate::state::administration::Administration,
) {
    let mut rules = world.wave_rules.write();
    let previous = crate::network::buildings::area::Area::from(&*rules);
    apply_global_rules(&mut rules, admin);
    world
        .game_state
        .infinite_resources
        .store(rules.infinite_resources, Ordering::Relaxed);
    let next = crate::network::buildings::area::Area::from(&*rules);
    drop(rules);
    crate::network::buildings::area::changed(world, previous, next);
    crate::network::simulation::objectives::restore_flags(world, &[]);
}

/// P0-7: strict-mode gate for unsupported map spawn groups. In strict mode
/// any skipped group rejects the map with the full diagnostic list (so waves
/// never disappear silently); otherwise each group is logged as a warning.
pub(crate) fn enforce_strict_spawn_groups(
    map_name: &str,
    diagnostics: &[String],
    strict: bool,
) -> std::io::Result<()> {
    if strict && !diagnostics.is_empty() {
        return Err(Error::new(
            ErrorKind::InvalidData,
            format!(
                "strict mode: map '{map_name}' has {} unsupported spawn group(s): {}",
                diagnostics.len(),
                diagnostics.join("; ")
            ),
        ));
    }
    for diagnostic in diagnostics {
        warn!("map '{}' spawn group skipped: {}", map_name, diagnostic);
    }
    Ok(())
}

/// P0-6: computes the authoritative `WaveRules` for a runtime mode switch.
/// The map's base rules are re-derived from the world template (so switching
/// back to survival restores the map's original `infiniteResources`, wave
/// timer and possession values instead of inheriting the sandbox preset).
/// Explicit map values override the preset. Returns an error when the
/// template cannot be inspected so the caller aborts BEFORE any mutation.
pub(crate) fn mode_transition_rules(
    world: &DynamicWorld,
    mode: GameMode,
) -> std::io::Result<WaveRules> {
    let metadata = crate::engine::world_stream::inspect_metadata(&world.network_template)?;
    Ok(hosted_map_rules(&metadata, mode).0)
}

/// The rules JSON a joining client must receive: the map's own rules with
/// every interpreted live field written from `rules`. Uninterpreted keys
/// (`class` hints, unknown TeamRule fields) stay on the original
/// object. Join, SetRules and MSAV export share this helper (ASTRA R01).
pub(crate) fn client_visible_rules_json(
    world: &DynamicWorld,
    rules: &WaveRules,
) -> std::io::Result<String> {
    let map_rules = crate::engine::world_stream::inspect_metadata(&world.network_template)?.rules;
    Ok(crate::network::units::serialize_live_rules_json(
        &map_rules, rules,
    ))
}

/// Resolve a fresh Gamemode preset, the map and stock dedicated-server
/// defaults. Global operator overrides are reapplied after loading saves.
fn hosted_map_rules(
    metadata: &crate::engine::world_stream::NetworkMetadata,
    mode: GameMode,
) -> (WaveRules, Vec<String>) {
    let mut preset = WaveRules::default();
    apply_game_mode_to_wave_rules(&mut preset, mode);
    let (mut rules, warnings) =
        crate::network::units::rules::parse_wave_rules_with_defaults(&metadata.rules, &preset);
    rules.apply_map_spawns();
    // ServerControl applies its stock global rules on PlayEvent.
    rules.reactor_explosions = false;
    rules.logic_unit_build = false;
    rules.logic_unit_deconstruct = false;
    (rules, warnings)
}

pub(crate) fn apply_game_mode_to_wave_rules(rules: &mut WaveRules, mode: GameMode) {
    match mode {
        GameMode::Sandbox => {
            // Gamemode.sandbox (v159.7 javap lambda$static$2):
            // infiniteResources=true, allowEditRules=true, waves=true,
            // waveTimer=false. It does NOT set instantBuild (that is
            // Gamemode.editor, lambda$static$7) — instant placement comes
            // from ConstructBlock.construct/deconstruct, which finish on
            // the first tick whenever `state.rules.infiniteResources` holds.
            rules.infinite_resources = true;
            rules.allow_edit_rules = true;
            rules.waves_enabled = true;
            rules.wave_timer = false;
        }
        GameMode::Survival => {
            // Gamemode.survival: waveTimer=true, waves=true. Players stay on
            // defaultTeam (sharded); waveTeam (crux) remains the enemy.
            rules.wave_timer = true;
            rules.waves_enabled = true;
        }
        GameMode::Pvp => {
            // Gamemode.pvp (v159.7 javap lambda$static$5): pvp=true,
            // attackMode=true, enemyCoreBuildRadius=600, build cost/speed
            // multipliers reset to 1 and unit factory speed doubles.
            rules.pvp = true;
            rules.attack_mode = true;
            rules.enemy_core_build_radius = 600.0;
            rules.build_cost_multiplier = 1.0;
            rules.build_speed_multiplier = 1.0;
            rules.unit_build_speed_multiplier = 2.0;
        }
        GameMode::Attack => {
            // Team.rules() in Gamemode.attack refers to the previously
            // active state, not the freshly constructed map Rules.
            rules.attack_mode = true;
            rules.wave_timer = true;
            rules.wave_spacing = crate::network::units::rules::DEFAULT_WAVE_SPACING;
        }
        GameMode::Editor => {
            rules.infinite_resources = true;
            rules.instant_build = true;
            rules.editor = true;
            rules.waves_enabled = false;
            rules.wave_timer = false;
        }
    }
}

pub(crate) fn fresh_world_from_template_for_mode(
    state: &GameState,
    network_template: Vec<u8>,
    map_name: String,
    save_path: PathBuf,
    mode: GameMode,
) -> std::io::Result<DynamicWorld> {
    prepare_round(state, network_template, map_name, save_path, Some(mode))
}

/// A mode starts a new match with a preset. With no mode the MSAV already
/// contains the active Rules, clocks and statistics of a running match.
pub(crate) fn prepare_round(
    state: &GameState,
    network_template: Vec<u8>,
    map_name: String,
    save_path: PathBuf,
    mode: Option<GameMode>,
) -> std::io::Result<DynamicWorld> {
    let base_map = crate::engine::world_stream::inspect_map(&network_template)?;
    let metadata = crate::engine::world_stream::inspect_metadata(&network_template)?;
    let width = i32::from(base_map.width);
    let height = i32::from(base_map.height);
    info!(
        "Prepared fresh world for map '{}' ({}x{})",
        map_name, width, height
    );
    let exploration = crate::engine::world_stream::exploration::load(
        &crate::engine::world_stream::inspect_custom_chunks(&network_template)?,
        width,
        height,
    )?;
    let sharded_unit_cap = sharded_unit_cap(&metadata.rules, &base_map.buildings);
    // Parse Rules before selecting fallback cores/spawns: defaultTeam and
    // waveTeam are map configuration, not fixed sharded/crux IDs.
    // P0-7: unsupported spawn groups warn in normal mode but reject the map
    // in strict mode with the full diagnostic list.
    let (wave_rules, spawn_diagnostics, mode, saved) = match mode {
        Some(mode) => {
            let (rules, warnings) = hosted_map_rules(&metadata, mode);
            (rules, warnings, mode, None)
        }
        None => {
            let (mut rules, warnings) =
                crate::network::units::parse_wave_rules_report(&metadata.rules);
            if warnings.iter().any(|w| w == "rules JSON does not parse") {
                return Err(Error::new(ErrorKind::InvalidData, "invalid saved rules"));
            }
            // SaveVersion.readRules replaces even an explicit empty list
            // with the default waves before sending the map to a client.
            rules.apply_map_spawns();
            let round = crate::engine::msav_roundtrip::resume::Round::read(&metadata, &rules)?;
            (rules, warnings, round.mode, Some(round))
        }
    };
    enforce_strict_spawn_groups(
        &map_name,
        &spawn_diagnostics,
        state.strict_mode.load(Ordering::Relaxed),
    )?;
    // Coreless custom maps are valid in the official server; retain the
    // legacy origin only as a spawn fallback rather than rejecting the map.
    let core_position = base_map
        .buildings
        .iter()
        .find(|building| {
            building.team == wave_rules.default_team && (339..=344).contains(&building.block)
        })
        .map(|building| building.position)
        .unwrap_or(0);
    let core_max_health = base_map
        .buildings
        .iter()
        .find(|building| building.position == core_position)
        .map(|building| crate::game::content::block_health(building.block))
        .unwrap_or_else(initial_core_health);
    // Keep every core in registration order. `cores` is a compatibility map
    // containing the first core for each team; the list is authoritative.
    let cores = DashMap::new();
    let team_core_lists = DashMap::new();
    let strategy = crate::state::strategy::Strategy::default();
    for building in &base_map.buildings {
        if (339..=344).contains(&building.block) {
            strategy.core_order.register(building.team);
            let core = TeamCore {
                position: building.position,
                block: building.block,
                health: building.health,
                max_health: crate::game::content::block_health(building.block),
            };
            team_core_lists
                .entry(building.team)
                .or_insert_with(Vec::new)
                .push(core);
            cores.entry(building.team).or_insert(core);
        }
    }
    *state.core_health.write() = cores.get(&1).map_or(core_max_health, |core| core.health);
    let core_summary: Vec<_> = team_core_lists
        .iter()
        .flat_map(|entry| {
            let team = *entry.key();
            entry
                .value()
                .iter()
                .map(move |core| {
                    format!(
                        "team {} at ({},{}) block {} hp {}",
                        team,
                        core.position >> 16,
                        core.position as i16,
                        core.block,
                        core.health
                    )
                })
                .collect::<Vec<_>>()
        })
        .collect();

    info!("Map '{}' team cores: {}", map_name, core_summary.join("; "));
    let mut base_building_templates = Vec::new();
    for building in &base_map.buildings {
        if (339..=344).contains(&building.block) {
            continue;
        }
        let occupied = block_footprint_in(width, height, building.position, building.block)
            .unwrap_or_else(|| vec![building.position]);
        let maximum = crate::game::content::block_health(building.block);
        base_building_templates.push(BaseBuildingState {
            position: building.position,
            block: building.block,
            team: building.team,
            health: building.health.min(maximum),
            occupied,
            inventory: building.inventory.clone(),
        });
    }
    // Map entities are live buildings too. Seed both compatibility base_buildings
    // and the authoritative tiles registry from the same decoded NetworkBuilding;
    // this is also what makes hot-host worlds retain inventories/modules.
    let initial_tiles = DashMap::new();
    let mut unit_links = Vec::new();
    for building in &base_map.buildings {
        let occupied = block_footprint_in(width, height, building.position, building.block)
            .unwrap_or_else(|| vec![building.position]);
        let (tile, links) = network_building_state(building, occupied);
        initial_tiles.insert(building.position, tile);
        if let Some(links) = links {
            unit_links.push((building.position, links));
        }
    }
    let team_build_plans = crate::engine::world_stream::inspect_team_plans(&network_template)?;
    // Official WaveSpawner: in Attack mode the enemy (waveTeam) cores are
    // additional ground spawn points — the crux base in a map like frontier
    // emits waves from its own core instead of the map's spawn overlays.
    // Combine overlay spawns with enemy-core positions when the map has them.
    let mut enemy_spawns = base_map.enemy_spawns();
    if mode == GameMode::Attack && wave_rules.waves_spawn_at_cores {
        extend_attack_spawns_for_team(&mut enemy_spawns, &base_map.buildings, wave_rules.wave_team);
    }
    // Wave generation comes from the loaded map's Rules, with the wave/team
    // contract retained above for every authoritative runtime consumer.
    info!(
        "Map '{}' wave rules: {} spawn groups, waveSpacing {} ticks, initialWaveSpacing {} ticks",
        map_name,
        wave_rules.spawn_groups.len(),
        wave_rules.wave_spacing,
        wave_rules.initial_wave_spacing
    );
    // First wave uses the map's initial spacing (official Logic.play()).
    *state.wave_time.write() = wave_rules.initial_wave_spacing;
    state
        .infinite_resources
        .store(wave_rules.infinite_resources, Ordering::Relaxed);
    let world = DynamicWorld {
        game_state: state.clone(),
        width,
        height,
        sharded_unit_cap,
        core_position,
        core_max_health,
        cores,
        team_core_lists,
        base_blocks: base_map.blocks,
        base_centers: base_map.block_centers,
        tile_data: base_map.tile_data,
        tile_extras: base_map.tile_extras,
        base_building_templates: base_building_templates.clone(),
        base_buildings: {
            let map = DashMap::new();
            for template in &base_building_templates {
                map.insert(template.position, template.clone());
            }
            map
        },
        floors: base_map.floors.clone(),
        overlays: base_map.overlays.clone(),
        enemy_spawns: parking_lot::RwLock::new(enemy_spawns),
        enemies: DashMap::new(),
        players: DashMap::new(),
        player_sessions: DashMap::new(),
        player_profiles: DashMap::new(),
        building_commands: DashMap::new(),
        unit_orders: DashMap::new(),
        next_player_unit_id: AtomicI32::new(2_500_000),
        next_enemy_id: AtomicI32::new(3_000_000),
        unit_group_order: parking_lot::Mutex::new(Vec::new()),
        strategy,
        projectiles: DashMap::new(),
        pending_projectiles: Default::default(),
        weapon_aims: Default::default(),
        next_projectile_id: AtomicI32::new(4_000_000),
        heal_suppression: DashMap::new(),
        tiles: initial_tiles,
        pending_builds: DashMap::new(),
        pending_breaks: DashMap::new(),
        mineable_ore: Default::default(),
        mono_mining_targets: DashMap::new(),
        tile_footprint: DashMap::new(),
        navigation_revision: AtomicU64::new(0),
        toward_navigation: Default::default(),
        ground_navigation: parking_lot::Mutex::new(None),
        leg_navigation: parking_lot::Mutex::new(None),
        naval_navigation: parking_lot::Mutex::new(None),
        hover_navigation: parking_lot::Mutex::new(None),
        save_path,
        logic_flags: DashMap::new(),
        logic_executors: DashMap::new(),
        logic_display_commands: DashMap::new(),
        base_drill_progress: DashMap::new(),
        base_factory_progress: DashMap::new(),
        base_mender_progress: DashMap::new(),
        team_build_plans: parking_lot::RwLock::new(team_build_plans),
        network_template: Arc::new(network_template),
        persistence_dirty: AtomicBool::new(false),
        persistence_lock: parking_lot::Mutex::new(()),
        wave_rules: parking_lot::RwLock::new(wave_rules),
        puddles: crate::network::buildings::puddles::PuddleSystem::new(),
        building_last_damage: DashMap::new(),
    };
    world.game_state.extras.assembler_drones.lock().clear();
    for (position, links) in unit_links {
        crate::network::buildings::unit_block::restore_links(&world, position, links);
    }
    crate::network::buildings::area::loaded(&world);
    if let Some(round) = saved {
        round.apply(&world);
    } else {
        crate::network::core_inventory::initialize_loadout(&world);
    }
    crate::network::simulation::units::builder::prebuild::sort_plans(&world);
    *world.strategy.fog.write() = exploration;
    crate::network::fog::update(&world, 3.);
    crate::network::simulation::weather::play(&world);
    crate::network::simulation::objectives::restore_flags(&world, &[]);
    Ok(world)
}

/// Resolved source for the `host <map>` console command.
#[derive(Debug, Clone)]
pub enum HostMapSource {
    /// The embedded 300x300 maze template (no external MSAV needed).
    EmbeddedTemplate,
    /// An official/custom MSAV file read from disk.
    Msav(Vec<u8>),
}

/// Resolves the `host <map>` argument to map bytes and its display name.
/// The argument may be a path to a `.msav` file or a bare map name resolved
/// against the default maps directory (`../core/assets/maps/default` relative
/// to the server working directory, matching the bundled repo layout).
pub fn resolve_host_map(map: &str) -> std::io::Result<(HostMapSource, String)> {
    // The bundled 300x300 template is the canonical maze; the `maze.msav`
    // shipped in this repo is an unsupported pre-v5 save, so the template
    // always wins for this name.
    if map == "maze" {
        return Ok((HostMapSource::EmbeddedTemplate, "maze".to_owned()));
    }
    let candidates = [
        map.to_string(),
        format!("{map}.msav"),
        format!("maps/{map}.msav"),
        format!("third_party/mindustry-maps/{map}.msav"),
        format!("../core/assets/maps/default/{map}.msav"),
    ];
    for candidate in &candidates {
        match std::fs::read(candidate) {
            Ok(bytes) => {
                // Skip files whose save version the MSAV codec cannot read
                // (the default maps directory contains v1-3 legacy editor maps).
                if crate::engine::save_io::SaveIO::read_meta(bytes.as_slice()).is_err() {
                    continue;
                }
                let name = Path::new(candidate)
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or(map)
                    .to_owned();
                return Ok((HostMapSource::Msav(bytes), name));
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    Err(Error::new(
        ErrorKind::NotFound,
        format!(
            "no readable map named '{map}' found (tried {})",
            candidates.join(", ")
        ),
    ))
}

/// Outcome of a successful `host` hot-swap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostMapResult {
    pub map_name: String,
    /// Connected players that received WorldDataBegin + the new world stream.
    pub restreamed: usize,
    /// Connections that were still loading the previous world and were kicked.
    pub kicked: usize,
}

/// Hot map swap used by `host <map> [mode]`: builds a fresh world from the
/// resolved MSAV, resets wave/game state, atomically replaces the shared
/// world, persists the fresh state to the active save (updating `map_name`)
/// and re-streams every connected player with `WorldDataBegin` followed by
/// their personalized new world stream. Players keep their identity (UUID,
/// name, color) and respawn at the new map's core after the client finishes
/// loading; connections still receiving the old world are kicked so they
/// reconnect to the new map.
/// Round 74d develop: world re-host counter for the runtime diagnostics
/// dump — any repeated host_map (map rotation loops, repeated re-streams)
/// shows up here immediately.
pub static HOST_MAP_EVENTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn host_map(
    store: &WorldStore,
    connections: &DashMap<i32, PendingConnection>,
    map: &str,
    mode: &str,
    admin: Option<&crate::state::administration::Administration>,
) -> std::io::Result<HostMapResult> {
    let event = HOST_MAP_EVENTS.fetch_add(1, Ordering::Relaxed) + 1;
    info!(
        target: "develop",
        "host_map event #{}: map='{}' mode='{}' connections={}",
        event,
        map,
        mode,
        connections.len()
    );
    let (source, map_name) = resolve_host_map(map)?;
    switch_match(
        store,
        connections,
        source,
        map_name,
        Some(GameMode::from_name(mode).unwrap_or(GameMode::Survival)),
        admin,
    )
}

pub(crate) fn resume_match(
    store: &WorldStore,
    connections: &DashMap<i32, PendingConnection>,
    msav: Vec<u8>,
    fallback_name: &str,
    admin: Option<&crate::state::administration::Administration>,
) -> std::io::Result<HostMapResult> {
    let meta = crate::engine::save_io::SaveIO::read_meta(msav.as_slice())?;
    let name = if meta.map_name.trim().is_empty() {
        fallback_name.to_owned()
    } else {
        meta.map_name
    };
    switch_match(
        store,
        connections,
        HostMapSource::Msav(msav),
        name,
        None,
        admin,
    )
}

/// Publish the prepared state through the existing console handles. Each
/// map owns its caches, timers, objectives and pending outbound messages.
fn publish_round(world: &mut DynamicWorld, previous: &GameState) {
    let ready = &world.game_state;
    *previous.map_name.write() = ready.map_name.read().clone();
    *previous.mode.write() = *ready.mode.read();
    *previous.core_health.write() = *ready.core_health.read();
    *previous.wave_time.write() = *ready.wave_time.read();
    previous
        .simulation_time
        .restore(ready.simulation_time.snapshot());
    *previous.game_stats.write() = ready.game_stats.read().clone();
    *previous.core_items.write() = ready.core_items.read().clone();
    previous.team_items.clear();
    for row in ready.team_items.iter() {
        previous.team_items.insert(*row.key(), row.value().clone());
    }
    previous
        .wave
        .store(ready.wave.load(Ordering::Relaxed), Ordering::Relaxed);
    previous.enemies_count.store(
        ready.enemies_count.load(Ordering::Relaxed),
        Ordering::Relaxed,
    );
    previous.infinite_resources.store(
        ready.infinite_resources.load(Ordering::Relaxed),
        Ordering::Relaxed,
    );
    previous.game_over.store(false, Ordering::Relaxed);
    previous.is_hosting.store(true, Ordering::SeqCst);
    world.game_state = GameState {
        extras: ready.extras.clone(),
        ..previous.clone()
    };
}

fn switch_match(
    store: &WorldStore,
    connections: &DashMap<i32, PendingConnection>,
    source: HostMapSource,
    map_name: String,
    mode: Option<GameMode>,
    admin: Option<&crate::state::administration::Administration>,
) -> std::io::Result<HostMapResult> {
    let template = match &source {
        HostMapSource::Msav(msav) => crate::engine::world_stream::replace_map_from_msav(
            crate::engine::world_stream::embedded_template(),
            msav,
        )
        .map_err(|error| {
            if let Ok(meta) = crate::engine::save_io::SaveIO::read_meta(msav.as_slice()) {
                if meta.version <= 3 {
                    return Error::new(
                        error.kind(),
                        format!(
                            "map '{map_name}' is a legacy MSAV (SaveVersion {}): {error}",
                            meta.version
                        ),
                    );
                }
            }
            error
        })?,
        HostMapSource::EmbeddedTemplate => crate::engine::world_stream::embedded_map_template()?,
    };

    let old_world = store.load();
    // Snapshot player state before the swap; DashMap entries are cloned so no
    // guard is held while the new world is built.
    let sessions: Vec<SessionPlayer> = old_world
        .player_sessions
        .iter()
        .map(|entry| entry.value().clone())
        .collect();
    let profiles: Vec<PlayerCombatState> = old_world
        .player_profiles
        .iter()
        .map(|entry| entry.value().clone())
        .collect();

    // Keep shared console and tick observers isolated from the candidate
    // until decoding, entity restoration and network projection succeed.
    let previous = &old_world.game_state;
    let state = GameState {
        simulation_version: previous.simulation_version,
        base_parts: previous.base_parts.clone(),
        strict_mode: previous.strict_mode.clone(),
        ..GameState::new()
    };
    let mut world = prepare_round(
        &state,
        template,
        map_name.clone(),
        old_world.save_path.clone(),
        mode,
    )?;
    let game_mode = mode.unwrap_or_else(|| *world.game_state.mode.read());
    if let HostMapSource::Msav(msav) = &source {
        crate::engine::msav_roundtrip::apply_msav_entities(&world, msav)?;
        crate::network::simulation::remaining::restore_pending_from_construct(&world);
        crate::network::buildings::power::restore_saved_links(&world);
    }

    crate::network::fog::update(&world, 3.);
    let state = &world.game_state;
    *state.map_name.write() = map_name.clone();
    *state.mode.write() = game_mode;
    if mode.is_some() {
        state.wave.store(1, Ordering::Relaxed);
        *state.wave_time.write() = world.wave_rules.read().initial_wave_spacing;
        *state.simulation_time.write() = 0.;
    }
    state.enemies_count.store(
        crate::network::combat::enemy::hostile_unit_count(&world),
        Ordering::Relaxed,
    );
    state.infinite_resources.store(
        world.wave_rules.read().infinite_resources,
        Ordering::Relaxed,
    );
    state.game_over.store(false, Ordering::Relaxed);
    state.is_hosting.store(true, Ordering::SeqCst);

    // Players keep their identity; their combat state respawns at the new
    // map's core of their own team (PvP maps carry one core per team).
    let mut restreamed = 0usize;
    let mut kicked = 0usize;
    let mut next_player_unit_id = world.next_player_unit_id.load(Ordering::Relaxed);
    for connection in connections.iter() {
        let player_id = player_id_for_connection(*connection.key());
        let Some(session) = sessions
            .iter()
            .find(|session| session.id == player_id)
            .cloned()
        else {
            if connection.player_name.read().is_some() {
                let payload = encode_typeio_string(
                    "[scarlet]Server switched maps; reconnect to load the new world.",
                )?;
                let frame = frame_generated_packet(KICK_PACKET_ID, &payload, false)?;
                enqueue_outbound(&connection, frame, true);
                kicked += 1;
            }
            continue;
        };
        restreamed += 1;
        next_player_unit_id = next_player_unit_id.max(session.unit_id.saturating_add(1));
        // Preserve the player's assigned team (PvP) across the map swap.
        let kept_team = profiles
            .iter()
            .find(|profile| profile.uuid == session.uuid)
            .map(|profile| profile.team)
            .unwrap_or(1);
        let (team_spawn_x, team_spawn_y) = core_world_for_team(&world, kept_team);
        let combat = PlayerCombatState {
            core_kind: Some(
                crate::network::wire::unit_control::player_core_unit_content_id(
                    &world,
                    kept_team,
                    team_spawn_x,
                    team_spawn_y,
                ),
            ),
            flag: 0.,
            payloads: Vec::new(),
            uuid: session.uuid.clone(),
            player_id,
            unit_id: session.unit_id,
            x: team_spawn_x,
            y: team_spawn_y,
            health: crate::network::combat::avatar::spawn_health(
                &world,
                kept_team,
                team_spawn_x,
                team_spawn_y,
            ),
            shield: 0.0,
            status_effect: -1,
            status_duration: 0.0,
            statuses: Vec::new(),
            dead: false,
            respawn_timer: 0.0,
            team: kept_team,
        };
        world.players.insert(session.unit_id, combat.clone());
        world
            .player_profiles
            .insert(session.uuid.clone(), combat.clone());
        let mut fresh = session.clone();
        fresh.x = team_spawn_x;
        fresh.y = team_spawn_y;
        fresh.mouse_x = team_spawn_x;
        fresh.mouse_y = team_spawn_y;
        fresh.rotation = 90.0;
        fresh.active_plans.clear();
        fresh.last_snapshot = -1;
        fresh.mining_position = None;
        fresh.mining_progress = 0.0;
        fresh.carried_item = -1;
        fresh.carried_amount = 0;
        world.player_sessions.insert(session.unit_id, fresh);
    }
    world
        .next_player_unit_id
        .store(next_player_unit_id, Ordering::Relaxed);
    for mut profile in profiles {
        let (profile_x, profile_y) = core_world_for_team(&world, profile.team);
        profile.x = profile_x;
        profile.y = profile_y;
        profile.health = crate::network::combat::avatar::spawn_health(
            &world,
            profile.team,
            profile_x,
            profile_y,
        );
        profile.shield = 0.0;
        profile.status_effect = -1;
        profile.statuses.clear();
        crate::network::units::StatusContainer::clear_statuses(&mut profile);
        profile.status_duration = 0.0;
        profile.dead = false;
        profile.respawn_timer = 0.0;
        world.player_profiles.insert(profile.uuid.clone(), profile);
    }

    // P2: global rules overrides (official `rules` command) apply after the
    // map rules + mode preset, before the world is published.
    if let Some(admin) = admin.as_ref() {
        apply_wave_rules_overrides(&world, admin);
    }

    // Build the shared map once, before sessions can observe its identity.
    let projection = project_world(&world)?;
    world
        .strategy
        .host_map
        .set(projection.map)
        .expect("fresh map was already streamed");

    // Atomic swap: the simulation and every connection pick up the new world
    // on their next loop iteration.
    publish_round(&mut world, previous);
    store.swap(world);
    let world = store.load();
    world
        .game_state
        .host_map_events
        .fetch_add(1, Ordering::Relaxed);

    // Persist the fresh state to the active save; this also records the new
    // map identity so later `load`/restart validations accept the file.
    let _guard = world.persistence_lock.lock();
    persist_tiles(
        &world.save_path,
        &world.tiles,
        &world.game_state,
        &world.enemies,
        &world.base_buildings,
        &world.player_profiles,
        &world.building_commands,
        &world.unit_orders,
        &world.team_build_plans.read(),
        world.as_ref(),
        &world.logic_flags,
        &world.puddles,
        crate::network::wire::persistence::checkpoint_rules_json(&world),
    )?;

    // Re-stream: WorldDataBegin resets the client world, then the new stream
    // makes it reload and re-send ConnectConfirm (official /sync flow,
    // WorldReloader + NetClient.worldDataBegin / finishConnecting).
    let wave = world.game_state.wave.load(Ordering::Relaxed);
    let wave_time = *world.game_state.wave_time.read();
    let tick = world.game_state.simulation_time.tick();
    let begin_frame = frame_generated_packet(WORLD_DATA_BEGIN_PACKET_ID, &[], false)?;
    for connection in connections.iter() {
        let player_id = player_id_for_connection(*connection.key());
        let Some(session) = sessions.iter().find(|session| session.id == player_id) else {
            continue;
        };
        let team = crate::network::wire::auth::player_team(&world, session);
        let stream = crate::engine::world_stream::personalize_for_session(
            &projection.template,
            crate::engine::world_stream::StreamPlayer {
                id: player_id,
                name: &session.name,
                color: session.color,
                position: Some(core_world_for_team(&world, team)),
                team,
                admin: session.admin,
            },
            (wave, wave_time, tick),
            world.game_state.extras.rand_seeds(),
            Some(&world),
        )?;
        enqueue_outbound(&connection, begin_frame.clone(), true);
        for frame in world_stream_frames(&stream)? {
            enqueue_outbound(&connection, frame, true);
        }
    }

    info!(
        "Hot map swap complete: '{}' [{:?}], {} player(s) re-streamed, {} connection(s) kicked",
        map_name, game_mode, restreamed, kicked
    );
    Ok(HostMapResult {
        map_name,
        restreamed,
        kicked,
    })
}

pub(crate) fn emit_game_over_packet_with_winner(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    winner: u8,
) {
    use crate::network::wire::encode::encode_info_message_frame;
    world.persistence_dirty.store(true, Ordering::Relaxed);
    if let Ok(frame) = frame_generated_packet(GAME_OVER_PACKET_ID, &[winner], false) {
        out.broadcast(frame);
    }
    // Official ServerControl game-over infoMessage (audit H14). The next-map
    // line of the official text is omitted: map rotation lives behind the
    // runtime/console boundary (ARCH002) and is not visible here.
    let pvp = matches!(
        *world.game_state.mode.read(),
        crate::state::game_state::GameMode::Pvp
    );
    let team_name = if winner == 1 { "sharded" } else { "crux" };
    let header = if pvp {
        format!("[accent]The []team {winner} ({team_name})[] is victorious![]\n")
    } else {
        "[scarlet]Game over![]\n".to_string()
    };
    // Config.roundExtraTime defaults to 10 seconds.
    let text = format!("{header}\nNew game begins in 10 seconds.");
    if let Ok(frame) = encode_info_message_frame(&text) {
        out.broadcast(frame);
    }
}

/// Survival/attack game over: the sharded core (team 1) was destroyed, so the
/// wave team (crux, id 2) wins.
pub(crate) fn emit_game_over_packet(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
) {
    emit_game_over_packet_with_winner(world, out, world.wave_rules.read().wave_team);
}

/// Official `NetServer.assignTeam` / default `TeamAssigner` (158.1): in PvP
/// the joiner lands on the active team with the fewest connected players.
/// Java skips waveTeam when `rules.waves` is set, derelict, teams without a
/// living core, and teams with `protectCores == false`. Tie-break is the
/// lowest team id (Java adds a tiny random jitter). Other modes keep
/// `rules.defaultTeam` (sharded = 1).
pub(crate) fn assign_team_for_join(world: &DynamicWorld, _uuid: &str, current_team: u8) -> u8 {
    let rules = world.wave_rules.read();
    if *world.game_state.mode.read() != GameMode::Pvp {
        return rules.default_team;
    }
    let wave_team = rules.wave_team;
    let waves = rules.waves_enabled;
    let mut counts: HashMap<u8, usize> = HashMap::new();
    for entry in world.players.iter() {
        let team = entry.value().team;
        if team != 0 {
            *counts.entry(team).or_insert(0) += 1;
        }
    }
    let mut pool: Vec<u8> = crate::network::world::registered_core_teams(world)
        .into_iter()
        .filter(|team| {
            if *team == 0 {
                return false;
            }
            if waves && *team == wave_team {
                return false;
            }
            if !rules.team_rule(*team).protect_cores {
                return false;
            }
            crate::network::world::team_core_snapshot(world, *team)
                .iter()
                .any(|core| core.health > 0.0)
        })
        .collect();
    drop(rules);
    pool.sort_unstable();
    pool.into_iter()
        .min_by_key(|team| (counts.get(team).copied().unwrap_or(0), *team))
        .unwrap_or(current_team)
}

/// Maps the official team names (Team.java) and numeric ids to a team id.
/// Returns None for unknown names; `0..=255` numeric ids are accepted like
/// `Team.get(id)` in the official server.
pub(crate) fn parse_team_id(team: &str) -> Option<u8> {
    let normalized = team.trim().to_lowercase();
    team_by_name(&normalized).or_else(|| normalized.parse::<u8>().ok())
}

/// The headless fillitems command accepts exact Team.name values, including
/// the numeric extension teams. Team assignment also accepts bare numbers.
pub(crate) fn team_by_name(name: &str) -> Option<u8> {
    match name {
        "derelict" => Some(0),
        "sharded" => Some(1),
        "crux" => Some(2),
        "malis" => Some(3),
        "green" => Some(4),
        "blue" => Some(5),
        "neoplastic" => Some(6),
        _ => {
            let number = name.strip_prefix("team#")?;
            number
                .parse::<u8>()
                .ok()
                .filter(|id| *id >= 7 && number == id.to_string())
        }
    }
}
