//! World data model. Types are shared by the network layer, the simulation
//! modules and the logic executor.

use crate::state::game_state::GameState;
use dashmap::DashMap;
use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::Arc;

/// Monotonic instance counter for [`DynamicTile::generation`]. Distinct
/// buildings that occupy the same tile (A destroyed, B placed) must not
/// share an identity: Java's `Building.isValid()` is `tile.build == this`.
static NEXT_BUILDING_GENERATION: AtomicU64 = AtomicU64::new(1);

/// Cheap instance identity of a live building. Position alone is not
/// enough: a new processor on the same tile is a different `Building`.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct BuildingIdentity {
    pub position: i32,
    pub generation: u64,
}

/// Raises the process-wide generation counter past `generation` so a later
/// stamp cannot reuse an id that already exists (or existed) on a tile.
pub fn note_building_generation(generation: u64) {
    let target = generation.saturating_add(1);
    let mut current = NEXT_BUILDING_GENERATION.load(Ordering::Relaxed);
    while current < target {
        match NEXT_BUILDING_GENERATION.compare_exchange_weak(
            current,
            target,
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => break,
            Err(actual) => current = actual,
        }
    }
}

/// Next unused building instance id.
pub fn next_building_generation() -> u64 {
    NEXT_BUILDING_GENERATION.fetch_add(1, Ordering::Relaxed)
}
use tracing::warn;

/// Player-only input fields. These travel with the player even when
/// the client still reports the previous unit during a change of control.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlayerSelection {
    pub block: Option<i16>,
    pub rotation: i32,
    pub typing: bool,
}

#[derive(Clone, Debug)]
pub struct SessionPlayer {
    pub id: i32,
    /// Unit currently possessed by this player. `unit_id` remains the
    /// persistent/core-unit identity used by player profiles; keeping the two
    /// concepts separate mirrors Mindustry's `Player.unit()` without
    /// re-keying the server's combat/profile maps when a player temporarily
    /// controls an AI unit or a `ControlBlock` proxy.
    pub controlled_unit: ControlledUnit,
    pub unit_id: i32,
    pub uuid: String,
    pub name: String,
    pub color: i32,
    pub last_snapshot: i32,
    /// Most recent accepted view in world units. Private to the connection
    /// and privileged logic, absent from the player sync body.
    pub viewport: [f32; 4],
    pub x: f32,
    pub y: f32,
    pub mouse_x: f32,
    pub mouse_y: f32,
    pub rotation: f32,
    pub velocity_x: f32,
    pub velocity_y: f32,
    pub boosting: bool,
    pub shooting: bool,
    pub building: bool,
    /// Command followed by the last incoming CommandAI unit this player
    /// possessed. Mirrors PlayerComp.lastCommand (`@NoSync`): runtime-only,
    /// player-owned state that is reset on reconnect.
    pub last_command: Option<u8>,
    /// Transient `Unit.dockedType` carried while this session possesses a
    /// unit. Not TypeIO. Set when leaving a spawned-by-core ship; UnitClear
    /// uses it when `coreUnitDock` (ASTRA C07).
    pub docked_type: Option<i16>,
    pub active_plans: HashSet<(bool, i32, i16)>,
    pub mining_position: Option<i32>,
    pub mining_progress: f32,

    pub carried_item: i16,
    pub carried_amount: i32,
    /// Legacy session fields retained for callers constructing this type.
    /// The live preview window stays with the player across unit changes.
    pub preview_plan_group: i32,
    pub preview_plans: Vec<u8>,
    pub selection: PlayerSelection,
    /// The body resolves minimum aim distance at input time, before moving.
    /// Player.writeSync still exposes the cursor's original coordinates.
    pub weapon_aim: Option<(f32, f32)>,
    /// Whether this player is a registered admin (Player.writeSync admin flag).
    pub admin: bool,
    /// Chat packet counter shared by session copies, independent of text filters.
    pub chat_rate: crate::network::wire::ChatRateLimiter,
}

/// Authoritative counterpart of TypeIO's unit reference discriminator.
///
/// The official wire uses type 2 for a regular unit and type 1 for the proxy
/// unit owned by a building (`BlockUnitc`). The core Alpha is represented
/// separately because its stable server ID is also the key of the persisted
/// player combat state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ControlledUnit {
    #[default]
    Core,
    Standard(i32),
    Building(i32),
}

impl ControlledUnit {
    pub(crate) fn standard_id(self) -> Option<i32> {
        match self {
            Self::Standard(id) => Some(id),
            _ => None,
        }
    }

    pub(crate) fn building_position(self) -> Option<i32> {
        match self {
            Self::Building(position) => Some(position),
            _ => None,
        }
    }
}

/// Combat body for a joined player. When they possess a Standard unit the
/// avatar in `players` is identity only (ASTRA C06).
pub(crate) fn possessed_unit_id(world: &DynamicWorld, player_combat_id: i32) -> Option<i32> {
    world
        .player_sessions
        .get(&player_combat_id)
        .and_then(|session| session.controlled_unit.standard_id())
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct DynamicTile {
    pub position: i32,
    pub block: i16,
    pub rotation: u8,
    pub team: u8,
    pub config: Vec<u8>,
    /// SwitchBlock enabled state (defaults to enabled, like the official
    /// `enabled = true` field on BuildingComp).
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    /// Optional base modules shared by snapshots, MSAV and checkpoints.
    #[serde(
        default,
        skip_serializing_if = "crate::game::building::BuildingModifiers::is_default"
    )]
    pub modifiers: crate::game::building::BuildingModifiers,
    /// MessageBlock / WorldMessageBlock text (TypeIO String config).
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub occupied: Vec<i32>,
    #[serde(default = "no_item")]
    pub stored_item: i16,
    #[serde(default)]
    pub stored_amount: i32,
    #[serde(default)]
    pub production_progress: f32,
    #[serde(default)]
    pub transport_progress: f32,
    #[serde(default)]
    pub ammo_units: f32,
    /// Current aim, beam length and ordered item ammunition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turret: Option<Box<crate::network::buildings::turret::TurretState>>,
    #[serde(default)]
    pub inventory: Vec<(i16, i32)>,
    /// Loaded assembler payloads (content id, amount) for UnitAssembler
    /// blocks (official BuildingComp.getPayloads / PayloadStack store).
    #[serde(default)]
    pub payload_inventory: Vec<(i16, i32)>,
    #[serde(default)]
    pub power_stored: f32,
    /// Linked power-node positions loaded from BuildingComp.PowerModule.
    #[serde(default)]
    pub power_links: Vec<i32>,
    /// Full LiquidModule contents; stored_liquid/liquid_amount are the
    /// compatibility current-liquid view used by older simulation paths.
    #[serde(default)]
    pub liquid_inventory: Vec<(i16, f32)>,
    #[serde(default = "no_item")]
    pub stored_liquid: i16,
    #[serde(default)]
    pub liquid_amount: f32,
    #[serde(default)]
    pub output_liquid_amount: f32,
    #[serde(default)]
    pub junction_items: Vec<(u8, i16, f32)>,
    #[serde(default)]
    pub mass_driver_incoming: Vec<(i32, i16, i32, f32)>,
    #[serde(default = "default_mass_driver_rotation")]
    pub mass_driver_rotation: f32,
    #[serde(default)]
    pub mass_driver_waiting: Vec<i32>,
    #[serde(default)]
    pub payload: Option<Box<CarriedPayload>>,
    #[serde(default)]
    pub payload_progress: f32,
    #[serde(default)]
    pub payload_rotation: f32,
    #[serde(default)]
    pub payload_accum: Vec<f32>,
    #[serde(default)]
    pub health: f32,
    #[serde(default)]
    pub door_open: bool,
    #[serde(default)]
    pub shield: f32,
    #[serde(default = "default_light_color")]
    pub light_color: i32,
    #[serde(default)]
    pub memory: Vec<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub building_data: Option<Box<crate::network::buildings::data::BuildingData>>,
    #[serde(default)]
    pub duct_rec_dir: u8,
    /// Logic turret control (`control shoot x y shoot` / `shootp`):
    /// `(aim_x, aim_y, shooting, target_unit_id)` in world units;
    /// A new command stores the sampled point with target_unit_id -1.
    /// Older saves may still name a live unit. None returns control to AI.
    #[serde(default)]
    pub logic_control: Option<(f32, f32, f32, i32)>,
    #[serde(default)]
    pub unloader_offset: i16,
    /// Per-item transport positions for conveyors (257/258/260) and stack
    /// conveyors (259): `(item, progress)`, FIFO head first. Plain conveyors
    /// keep progress in 0..=1 with official 0.4 spacing; old saves are healed
    /// deterministically by the logistics simulation and snapshot encoder.
    /// The official client animates each item individually (ConveyorBuild
    /// keeps `ids/xs/ys` arrays and moves them locally between snapshots), so
    /// one shared `transport_progress` makes items jump in place (micro
    /// stutters). Empty for non-transport blocks and old saves.
    #[serde(default)]
    pub conveyor_items: Vec<(i16, f32)>,
    /// P0-10: typed private metadata for unit factories (Serpulo 377-379
    /// and Erekir fabricators 386-388).
    /// The official `UnitFactoryBuild` keeps its selected command in a
    /// dedicated building field; the legacy checkpoint format smuggled it
    /// into `config` as a `[254, command]` suffix. Loads migrate that suffix
    /// here so `config` stays a pure TypeIO object and serializers never
    /// emit ambiguous `Vec<u8>`.
    #[serde(default)]
    pub factory_command: Option<u8>,
    /// P1: official StackConveyor state machine (StackConveyorBuild):
    /// stateMove=0, stateLoad=1, stateUnload=2.
    #[serde(default)]
    pub stack_state: u8,
    /// P1: the upstream tile this conveyor is reeling from (official `link`,
    /// -1 = empty). Runtime state, not config.
    #[serde(default = "no_link")]
    pub stack_link: i32,
    /// P1: reel/transfer cooldown (official `cooldown`, clamped 0..recharge).
    #[serde(default)]
    pub stack_cooldown: f32,
    /// Instance identity of this building. Distinct from `position`: a new
    /// block on the same tile (even the same block id) is a new Building in
    /// 158.1 (`tile.build == this`). Default 0 for map tiles and old saves.
    #[serde(default)]
    pub generation: u64,
}

impl DynamicTile {
    /// A carried building keeps the last consumer sample while in flight.
    /// World placement restores the live network as its source of power.
    pub(crate) fn into_world_tile(mut self) -> Self {
        if let Some(held) = self.modifiers.carried.take() {
            if held.released && matches!(self.block, 377..=383 | 386..=392) {
                if let Some(CarriedPayload::Unit(unit)) = self.payload.as_deref_mut() {
                    unit.mark_live_output();
                }
            }
            self.modifiers.read_efficiency(self.block, held.efficiency);
            if crate::game::content::block_stats(self.block).unbuffered_consumer {
                self.modifiers.power_ready = Some(held.power_ready);
            }
        }
        self
    }

    pub fn identity(&self) -> BuildingIdentity {
        BuildingIdentity {
            position: self.position,
            generation: self.generation,
        }
    }
}

impl Default for DynamicTile {
    fn default() -> Self {
        DynamicTile {
            logic_control: None,
            position: 0,
            block: 0,
            rotation: 0,
            team: 0,
            config: Vec::new(),
            enabled: true,
            message: None,
            occupied: Vec::new(),
            stored_item: -1,
            stored_amount: 0,
            production_progress: 0.0,
            transport_progress: 0.0,
            ammo_units: 0.0,
            inventory: Vec::new(),
            payload_inventory: Vec::new(),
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
            health: 1.0,
            door_open: false,
            shield: 0.0,
            light_color: crate::network::world::default_light_color(),
            modifiers: Default::default(),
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
        }
    }
}

pub(crate) const fn no_link() -> i32 {
    -1
}

/// Pal.accent.rgba() (LightBlock default).
pub(crate) const fn default_light_color() -> i32 {
    0xffd37fff_u32 as i32
}

pub(crate) const fn no_item() -> i16 {
    -1
}

pub(crate) const fn default_enabled() -> bool {
    true
}

pub(crate) const fn permanent_status_duration() -> f32 {
    f32::MAX
}

pub(crate) const fn default_mass_driver_rotation() -> f32 {
    90.0
}

#[derive(Clone, serde::Deserialize, serde::Serialize)]
pub struct PersistedWorld {
    pub(crate) version: u8,
    #[serde(default)]
    pub(crate) map_name: String,
    pub(crate) tiles: Vec<DynamicTile>,
    pub(crate) core_items: Vec<i32>,
    #[serde(default = "initial_wave")]
    pub(crate) wave: u32,
    #[serde(default = "initial_wave_time")]
    pub(crate) wave_time: f32,
    #[serde(default = "initial_core_health")]
    pub(crate) core_health: f32,
    #[serde(default)]
    pub(crate) enemies: Vec<EnemyUnit>,
    #[serde(default)]
    pub(crate) base_building_health: Vec<PersistedBaseBuildingHealth>,
    #[serde(default)]
    pub(crate) players: Vec<PlayerCombatState>,
    #[serde(default)]
    pub(crate) building_commands: Vec<BuildingCommand>,
    #[serde(default)]
    pub(crate) unit_orders: Vec<UnitOrder>,
    /// Optional in revision 15 so existing checkpoints still load.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) assembler_drones: Vec<(i32, crate::state::game_state::AssemblerDroneBind)>,
    /// Per-team build plans carried by the map (SaveVersion.writeTeamBlocks);
    /// revision 9 persists them so a save/load cycle does not drop them.
    #[serde(default)]
    pub(crate) team_build_plans: crate::engine::typeio::TeamBlocks,
    /// Presence marks a complete topology, including teams that lost their
    /// last core. Older checkpoints overlaid their records on map defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) core_team_order: Option<Vec<u8>>,
    /// Per-team cores (position + current health). Revision 10; saves from
    /// earlier revisions have no entry and re-derive the cores from the map.
    #[serde(default)]
    pub(crate) team_cores: Vec<PersistedTeamCore>,
    /// Per-team core item inventories. Revision 11; team 1 stays in the
    /// legacy `core_items` field, so saves from earlier revisions load with
    /// `team_items` empty (other teams fall back to an empty inventory).
    #[serde(default)]
    pub(crate) team_items: Vec<PersistedTeamItems>,
    /// Accumulated simulation ticks (official SaveVersion.writeMeta "tick" =
    /// `state.tick`). Revision 12.
    #[serde(default)]
    pub(crate) simulation_time: f64,
    /// Capped Arc time when the server has seen a frame longer than four ticks.
    /// Older checkpoints shared the elapsed clock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) timer_time: Option<f64>,
    /// Absolute interval time when a map switch leaves the process clock
    /// ahead of the current round. Older readers ignore this extension
    /// and keep their original single-clock behaviour on those saves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) carried_timer_time: Option<f64>,
    /// Global logic flags (setflag/getflag), persisted for save/load parity.
    /// Revision 12; absent in older saves.
    #[serde(default)]
    pub(crate) logic_flags: Vec<(String, f64)>,
    /// Official GameStats (game-over statistics). Revision 13.
    #[serde(default)]
    pub(crate) game_stats: crate::state::game_state::GameStats,
    /// Authoritative puddles (round 73, revision 14). The official server
    /// syncs them via entity snapshots (classId 13) and persists them in
    /// MSAV; the JSON checkpoint does the same so save/load keeps the
    /// puddles the client is drawing. Absent in earlier revisions.
    #[serde(default)]
    pub(crate) puddles: Vec<PersistedPuddle>,
    /// Optional for older checkpoints. Keep the live fire timers.
    #[serde(default)]
    pub(crate) fires: Vec<(i32, crate::network::buildings::puddles::FireState)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) weather: Option<crate::state::weather::WeatherState>,
    /// Standalone fresh terrain. Native saves and campaign archives
    /// already carry materialized floors, overlays and obstacles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) terrain_seed: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) map_start: Option<crate::state::game_state::MapStart>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) driver_bolts: Vec<crate::network::combat::bolts::Saved>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) launches: Vec<crate::state::launch::Flight>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) entity_groups: Option<crate::state::strategy::sync::SavedGroups>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) pending_cap_deaths: Vec<i32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) falls: Vec<crate::state::destruction::Fall>,
    /// Weapon timers and queued callbacks only live in Oxide checkpoints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) combat: Option<crate::network::combat::checkpoint::Saved>,
    /// GlobalVars.rand words. Earlier checkpoints have no shared stream.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) logic_random: Option<(i64, i64)>,
    /// Additive in revision 15. Only an explicit campaign launch selects
    /// a sector to resume after restart.
    #[serde(
        default,
        skip_serializing_if = "crate::state::campaign::Campaign::empty"
    )]
    pub(crate) campaign: crate::state::campaign::Campaign,
    /// Live Rules JSON (ASTRA R02, revision 15). Map + Gamemode + setrule /
    /// operator overrides as the client would see them. Empty in older saves:
    /// those keep the map-derived `WaveRules`.
    #[serde(default)]
    pub(crate) rules_json: String,
    /// Native static-fog-data runs. Older snapshots omit this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) static_fog: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) markers: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "TerrainEdits::empty")]
    pub(crate) terrain: TerrainEdits,
}

/// Sparse overrides relative to the map file. An explicit zero overlay
/// removes any ore at the original location.
#[derive(Default, Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct TerrainEdits {
    pub floors: Vec<(i32, i16)>,
    pub overlays: Vec<(i32, i16)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub data: Vec<(i32, [u8; 6])>,
    /// Only a JSON continuation preserves WaveSpawner's live unordered
    /// list. A native map load scans the saved overlay layer in row order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spawn_order: Vec<(i16, i16)>,
    /// Types observed during block changes, including floors that have
    /// since disappeared. A floor-only edit can leave an explicit zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indexed_metals: Option<u8>,
    /// The active building index after placement, removal or capture.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub site_order: Vec<crate::network::units::nearby::sites::checkpoint::Layout>,
    /// Active slot order, sleeping IDs and the previous idle time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub building_order: Option<crate::state::physics::BuildingOrder>,
    /// Surviving power graph members in summation order, including cable edits.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub power_order: Vec<i32>,
    /// Ordered heat contacts and shared snapshots of upstream conductors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heat: Option<crate::network::economy::heat::contacts::Snapshot>,
}

/// Identity and configuration actually sent to a joining player. Health,
/// modules and progress can change every tick and arrive in the normal
/// block snapshots. Replacing their buildings would discard that state.
#[derive(Debug)]
pub(crate) struct StreamBuilding {
    pub block: i16,
    pub generation: u64,
    pub health: f32,
    pub target: Option<i16>,
    pub team: u8,
    pub rotation: u8,
    pub config: Vec<u8>,
}

impl StreamBuilding {
    pub fn matches(&self, t: &DynamicTile) -> bool {
        self.block == t.block
            && self.generation == t.generation
            && self.team == t.team
            && self.rotation == t.rotation
    }
}

#[derive(Debug, Default)]
pub(crate) struct StreamMap {
    pub buildings: std::collections::BTreeMap<i32, StreamBuilding>,
    pub terrain: TerrainEdits,
}

impl StreamMap {
    pub(crate) fn from_tiles(tiles: Vec<DynamicTile>, terrain: TerrainEdits) -> Self {
        let buildings = tiles
            .into_iter()
            .filter(|t| t.block > 0)
            .map(|t| {
                (
                    t.position,
                    StreamBuilding {
                        block: t.block,
                        generation: t.generation,
                        health: crate::network::buildings::snapshot::dynamic_tile_health(&t),
                        target: crate::network::buildings::construction::is_construct_block(
                            t.block,
                        )
                        .then_some(t.stored_amount as i16),
                        team: t.team,
                        rotation: t.rotation,
                        config: t.config,
                    },
                )
            })
            .collect();
        Self { buildings, terrain }
    }
}

impl TerrainEdits {
    pub(crate) fn capture(state: &GameState) -> Self {
        let sorted_layer = |map: &DashMap<i32, i16>| {
            let mut layer: Vec<_> = map.iter().map(|entry| (*entry.key(), *entry)).collect();
            layer.sort_unstable_by_key(|entry| entry.0);
            layer
        };
        let mut data: Vec<_> = state
            .extras
            .terrain_data
            .iter()
            .map(|entry| (*entry.key(), *entry))
            .collect();
        data.sort_unstable_by_key(|entry| entry.0);
        Self {
            data,
            spawn_order: Vec::new(),
            indexed_metals: None,
            site_order: Vec::new(),
            power_order: Vec::new(),
            building_order: None,
            heat: None,
            floors: sorted_layer(&state.extras.floor_overrides),
            overlays: sorted_layer(&state.extras.overlay_overrides),
        }
    }
    pub(crate) fn base_data(world: &DynamicWorld, index: usize) -> [u8; 6] {
        world
            .tile_extras
            .binary_search_by_key(&index, |e| e.0)
            .map(|i| world.tile_extras[i].1)
            .unwrap_or_default()
    }
    pub(crate) fn data_at(&self, world: &DynamicWorld, pos: i32, index: usize) -> [u8; 6] {
        self.data
            .binary_search_by_key(&pos, |e| e.0)
            .map(|i| self.data[i].1)
            .unwrap_or_else(|_| Self::base_data(world, index))
    }
    fn empty(&self) -> bool {
        self.floors.is_empty()
            && self.overlays.is_empty()
            && self.data.is_empty()
            && self.spawn_order.is_empty()
            && self.indexed_metals.is_none()
            && self.site_order.is_empty()
            && self.power_order.is_empty()
            && self.building_order.is_none()
            && self.heat.is_none()
    }
}

/// One puddle in the JSON checkpoint (round 73, revision 14).
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub(crate) struct PersistedPuddle {
    pub(crate) position: i32,
    #[serde(default)]
    pub(crate) center: Option<(f32, f32)>,
    pub(crate) liquid: i16,
    pub(crate) amount: f32,
    pub(crate) entity_id: i32,
}

/// One team's core inventory snapshot (`{team, items[item_id]}`).
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub(crate) struct PersistedTeamItems {
    pub(crate) team: u8,
    pub(crate) items: Vec<i32>,
}

#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize)]
pub struct PersistedTeamCore {
    pub(crate) team: u8,
    pub(crate) position: i32,
    pub(crate) block: i16,
    pub(crate) health: f32,
    pub(crate) max_health: f32,
}

/// One registered core. Registration order determines the team's primary
/// core and is preserved independently of the packed tile addresses.
#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize)]
pub struct TeamCore {
    pub(crate) position: i32,
    pub(crate) block: i16,
    pub(crate) health: f32,
    pub(crate) max_health: f32,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct PersistedBaseBuildingHealth {
    pub position: i32,
    pub health: f32,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct BuildingCommand {
    pub position: i32,
    pub target_x: f32,
    pub target_y: f32,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct UnitOrder {
    pub unit_id: i32,
    pub command: u8,
    #[serde(default)]
    pub stances: u32,
    #[serde(default)]
    pub payload_cooldown: f32,
    #[serde(default)]
    pub target_kind: u8,
    #[serde(default = "negative_one")]
    pub target_id: i32,
    #[serde(default)]
    pub target_x: Option<f32>,
    #[serde(default)]
    pub target_y: Option<f32>,
    /// LogicAI `control` mode (desktop 158.1 LogicAI.java): 0 idle, 1 stop,
    /// 2 move. Only meaningful while [`UnitAuthority::Logic`] holds the unit.
    #[serde(default)]
    pub logic_control: u8,
    #[serde(default)]
    pub queue: Vec<UnitOrderTarget>,
}

impl Default for UnitOrder {
    fn default() -> Self {
        Self {
            unit_id: 0,
            command: 0,
            stances: 0,
            payload_cooldown: 0.0,
            target_kind: 0,
            target_id: -1,
            target_x: None,
            target_y: None,
            logic_control: logic_control::IDLE,
            queue: Vec::new(),
        }
    }
}

/// LogicAI `LUnitControl` values mirrored for [`UnitOrder::logic_control`].
pub(crate) mod logic_control {
    pub(crate) const IDLE: u8 = 0;
    pub(crate) const STOP: u8 = 1;
    pub(crate) const MOVE: u8 = 2;
    pub(crate) const PATHFIND: u8 = 3;
    /// `ucontrol approach`: like MOVE but the unit halts once inside the
    /// approach radius (LogicAI `moveTo(target, moveRad - 7f, 7, ...)`).
    /// The radius itself travels in [`UnitOrder::target_id`] as raw
    /// `f32::to_bits` (movement orders otherwise keep it at -1).
    pub(crate) const APPROACH: u8 = 4;
    /// `ucontrol autoPathfind`: LogicAI hunts the closest enemy core
    /// (`unit.closestEnemyCore()`); flying units move directly, ground units
    /// use the ControlPathfinder.
    pub(crate) const AUTO_PATHFIND: u8 = 5;
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct UnitOrderTarget {
    pub kind: u8,
    #[serde(default = "negative_one")]
    pub id: i32,
    pub x: f32,
    pub y: f32,
}

impl UnitOrderTarget {
    /// Retain a demolished building's tile for wire/save output. A
    /// replacement at the same position must never satisfy this lock.
    pub(crate) const RETIRED_BUILDING: u8 = 3;
}

impl UnitOrder {
    pub(crate) fn rts_kind(&self) -> bool {
        matches!(self.target_kind, 0..=2 | UnitOrderTarget::RETIRED_BUILDING)
    }
}

/// P0-01: the single authoritative answer to "who controls this unit".
///
/// `UnitOrder` keeps describing WHAT the unit was told to do (command,
/// target, queue, stances) and must never be used on its own to decide
/// control ownership — the official split is `Unit.controller` (who)
/// versus `CommandAI.hasCommand()` (what; 158.1: `targetPos != null`, see
/// [`crate::network::units::unit_has_active_rts_command`]). The mere
/// existence of a `UnitOrder` therefore never implies an active RTS
/// command: factory and wave spawns carry default orders without targets.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum UnitAuthority {
    /// `type.createController` AI — wave AI, or a CommandAI unit whose team
    /// is not player-commandable. The common default.
    #[default]
    DefaultAi,
    /// Player RTS orders hold the unit (`CommandAI`); whether a command is
    /// currently ACTIVE is answered by the order's target, not by this tag.
    Command,
    /// A logic processor drives the unit (`LogicAI`): `processor_pos`
    /// locates the owning processor, `processor_generation` is the
    /// Building instance that acquired the lease (Java's `la.controller`
    /// object identity), and `remaining_ticks` mirrors the LogicAI control
    /// timeout.
    Logic {
        processor_pos: i32,
        remaining_ticks: f32,
        #[serde(default)]
        processor_generation: u64,
    },
    /// A player possesses the unit (`Player` controller).
    Player { player_id: i32 },
}

pub(crate) const fn negative_one() -> i32 {
    -1
}

pub(crate) const fn initial_wave() -> u32 {
    1
}

pub(crate) const fn initial_wave_time() -> f32 {
    180.0
}

pub(crate) const fn initial_core_health() -> f32 {
    6000.0
}

pub(crate) enum PersistedWorldCompat {
    Current(Box<PersistedWorld>),
    Legacy(Vec<DynamicTile>),
}

// Dispatch on the outer JSON container. Buffering the complete world via
// serde(untagged) drops serde_json's integer-key conversion for nested
// maps such as the sector's per-item freight history.
impl<'de> serde::Deserialize<'de> for PersistedWorldCompat {
    fn deserialize<D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        use serde::de::{value, Deserialize, MapAccess, SeqAccess, Visitor};

        struct WorldReader;
        impl<'de> Visitor<'de> for WorldReader {
            type Value = PersistedWorldCompat;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a saved world or a legacy tile array")
            }
            fn visit_map<A: MapAccess<'de>>(self, fields: A) -> Result<Self::Value, A::Error> {
                Box::deserialize(value::MapAccessDeserializer::new(fields))
                    .map(PersistedWorldCompat::Current)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, tiles: A) -> Result<Self::Value, A::Error> {
                Vec::deserialize(value::SeqAccessDeserializer::new(tiles))
                    .map(PersistedWorldCompat::Legacy)
            }
        }

        input.deserialize_any(WorldReader)
    }
}

pub struct LoadedWorld {
    pub tiles: DashMap<i32, DynamicTile>,
    pub core_items: Option<Vec<i32>>,
    pub wave: Option<u32>,
    pub wave_time: Option<f32>,
    pub core_health: Option<f32>,
    pub enemies: Vec<EnemyUnit>,
    pub base_building_health: Vec<PersistedBaseBuildingHealth>,
    pub players: Vec<PlayerCombatState>,
    pub building_commands: Vec<BuildingCommand>,
    pub unit_orders: Vec<UnitOrder>,
    pub(crate) assembler_drones: Vec<(i32, crate::state::game_state::AssemblerDroneBind)>,
    pub map_name: Option<String>,
    pub team_build_plans: crate::engine::typeio::TeamBlocks,
    pub(crate) team_cores: Vec<PersistedTeamCore>,
    pub(crate) core_team_order: Option<Vec<u8>>,
    /// Persisted per-team item inventories (revision 11; empty for v<=10).
    pub(crate) team_items: Vec<PersistedTeamItems>,
    /// Persisted simulation ticks (revision 12; None for v<=11).
    pub(crate) simulation_time: Option<crate::state::clock::ClockValue>,
    /// Persisted global logic flags (revision 12; empty for v<=11).
    pub(crate) logic_flags: Vec<(String, f64)>,
    /// Persisted GameStats (revision 13; default for v<=12).
    pub(crate) game_stats: crate::state::game_state::GameStats,
    /// Persisted puddles (revision 14; empty for v<=13).
    pub(crate) puddles: Vec<PersistedPuddle>,
    pub(crate) fires: Vec<(i32, crate::network::buildings::puddles::FireState)>,
    pub(crate) weather: Option<crate::state::weather::WeatherState>,
    pub(crate) driver_bolts: Vec<crate::network::combat::bolts::Saved>,
    pub(crate) pending_cap_deaths: Vec<i32>,
    pub(crate) falls: Vec<crate::state::destruction::Fall>,
    pub(crate) launches: Vec<crate::state::launch::Flight>,
    pub(crate) entity_groups: Option<crate::state::strategy::sync::SavedGroups>,
    pub(crate) combat: Option<crate::network::combat::checkpoint::Saved>,
    pub(crate) logic_random: Option<(i64, i64)>,
    pub(crate) terrain_seed: Option<i64>,
    pub(crate) map_start: Option<crate::state::game_state::MapStart>,
    pub(crate) campaign: crate::state::campaign::Campaign,
    /// Live Rules JSON (revision 15; empty for v<=14).
    pub(crate) rules_json: String,
    pub(crate) static_fog: Option<crate::game::fog::Fog>,
    pub(crate) markers: Option<crate::engine::world_stream::markers::Map>,
    pub(crate) terrain: TerrainEdits,
}

pub struct DynamicWorld {
    pub(crate) game_state: GameState,
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) sharded_unit_cap: i32,
    pub(crate) core_position: i32,
    pub(crate) core_max_health: f32,
    /// Legacy representative core per team, retained for API/save compatibility.
    /// The authoritative topology is `team_core_lists`, which preserves every
    /// core in registration order.
    pub cores: DashMap<u8, TeamCore>,
    /// All live cores grouped by team, in the same order Java's TeamData.cores
    /// receives them. A team's inventory is shared independently in GameState.
    pub team_core_lists: DashMap<u8, Vec<TeamCore>>,
    pub(crate) base_blocks: Vec<i16>,
    pub(crate) base_centers: Vec<bool>,
    pub(crate) tile_data: Vec<u8>,
    /// Additional floor, overlay and block data in map index order.
    pub(crate) tile_extras: Vec<(usize, [u8; 6])>,
    pub(crate) base_building_templates: Vec<BaseBuildingState>,
    pub(crate) base_buildings: DashMap<i32, BaseBuildingState>,
    pub(crate) floors: Vec<i16>,
    pub(crate) overlays: Vec<i16>,
    /// WaveSpawner.getSpawns in iteration order. This holds only the
    /// spawn overlays. A wave visits the current attack cores separately.
    pub(crate) enemy_spawns: parking_lot::RwLock<Vec<(i16, i16)>>,
    pub(crate) enemies: DashMap<i32, EnemyUnit>,
    /// Insertion order of live units, mirroring `Groups.unit` (desktop 158.1
    /// `EntityGroup` backing `Seq(ordered=false)`): add appends, remove is
    /// swap-remove. `ubind @UnitType` rebuilds `TeamData.unitCache` by
    /// iterating this sequence — not by unit id.
    pub(crate) unit_group_order: parking_lot::Mutex<crate::state::physics::UnitGroup>,
    /// Decision timers, incoming damage and per-unit command memory.
    pub(crate) strategy: crate::state::strategy::Strategy,
    pub(crate) players: DashMap<i32, PlayerCombatState>,
    pub(crate) player_sessions: DashMap<i32, SessionPlayer>,
    pub(crate) player_profiles: DashMap<String, PlayerCombatState>,
    pub(crate) building_commands: DashMap<i32, BuildingCommand>,
    pub(crate) unit_orders: DashMap<i32, UnitOrder>,
    pub(crate) next_player_unit_id: AtomicI32,
    pub(crate) next_enemy_id: Arc<AtomicI32>,
    pub(crate) projectiles: DashMap<i32, Projectile>,
    /// Scheduled shots which have not yet become live projectiles.
    pub(crate) pending_projectiles: DashMap<i32, PendingProjectile>,
    /// Current weapon aim by (building owner, entity/packed tile id).
    pub(crate) weapon_aims: DashMap<(bool, i32), (f32, f32)>,
    pub(crate) next_projectile_id: AtomicI32,
    pub(crate) heal_suppression: DashMap<i32, f32>,
    /// Official `BuildingComp.lastDamageTime` stand-in for standing dynamic
    /// and base buildings (position -> simulation tick of last damage). Feeds
    /// the RepairBeamWeapon `wasRecentlyDamaged` window.
    pub(crate) building_last_damage: DashMap<i32, f32>,
    pub(crate) tiles: DashMap<i32, DynamicTile>,
    pub(crate) pending_builds: DashMap<i32, PendingBuild>,
    pub(crate) pending_breaks: DashMap<i32, PendingBreak>,
    /// Live BlockIndexer quadrants, built on the first ore query.
    pub(crate) mineable_ore:
        std::sync::OnceLock<parking_lot::RwLock<crate::network::units::mining::OreIndex>>,
    /// Round 74d: per-tick footprint index (every occupied position ->
    /// origin tile) rebuilt once per world tick. Makes `dynamic_at` and
    /// `effective_block` O(1) in the hot logistics path — the legacy linear
    /// scan over every tile made the tick 20-32 ms with ~360 tiles.
    pub(crate) tile_footprint: DashMap<i32, i32>,
    /// Transient MinerAI item selection and target timers.
    pub(crate) mono_mining_targets: DashMap<i32, crate::network::units::mining::MiningTarget>,
    pub(crate) navigation_revision: AtomicU64,
    /// Position-target fields must never be shared between world instances.
    pub(crate) toward_navigation:
        parking_lot::Mutex<crate::network::combat::enemy::TowardNavigationCache>,
    pub(crate) ground_navigation: parking_lot::Mutex<Option<NavigationField>>,
    pub(crate) leg_navigation: parking_lot::Mutex<Option<NavigationField>>,
    /// Naval flowfield (audit H13): water-only passability for naval units.
    pub(crate) naval_navigation: parking_lot::Mutex<Option<NavigationField>>,
    pub(crate) hover_navigation: parking_lot::Mutex<Option<NavigationField>>,
    pub(crate) save_path: PathBuf,
    pub(crate) team_build_plans: parking_lot::RwLock<crate::engine::typeio::TeamBlocks>,
    /// Global logic flags (setflag/getflag), keyed by name.
    pub logic_flags: DashMap<String, f64>,
    /// Live logic executors for processor tiles (432-434), keyed by position.
    pub(crate) logic_executors: DashMap<i32, crate::logic::ExecutorState>,
    /// Pending packed DisplayCmd values for logic displays. This mirrors
    /// LogicDisplayBuild.commands; it is transient rendering state and is not
    /// persisted in the world delta.
    pub(crate) logic_display_commands: DashMap<i32, crate::network::buildings::logic_io::Display>,
    pub(crate) network_template: Arc<Vec<u8>>,
    pub(crate) persistence_dirty: AtomicBool,
    pub(crate) persistence_lock: parking_lot::Mutex<()>,
    /// Wave generation rules parsed from the loaded map's rules JSON
    /// (`Rules.spawns`, `waveSpacing`, `initialWaveSpacing`).
    pub(crate) wave_rules: parking_lot::RwLock<crate::network::units::WaveRules>,
    /// P1: authoritative puddle model (liquid leaks; see buildings/puddles.rs).
    pub puddles: crate::network::buildings::puddles::PuddleSystem,
}

impl crate::network::units::StatusContainer for EnemyUnit {
    fn status_meter(&self) -> Option<&crate::network::buildings::dummy::Counter> {
        self.tether.as_deref()?.dummy.as_ref()
    }

    fn status_effect(&self) -> i16 {
        self.status_effect
    }
    fn status_fields(
        &mut self,
    ) -> (
        &mut i16,
        &mut f32,
        &mut Vec<crate::game::status::ActiveStatus>,
    ) {
        (
            &mut self.status_effect,
            &mut self.status_duration,
            &mut self.statuses,
        )
    }
    fn statuses_ref(&self) -> &[crate::game::status::ActiveStatus] {
        &self.statuses
    }
    fn unit_type_id(&self) -> i16 {
        self.unit_type
    }
    fn status_team(&self) -> u8 {
        self.team
    }
    fn status_vitals(&mut self) -> (&mut f32, &mut f32) {
        (&mut self.health, &mut self.shield)
    }

    fn status_aggregate_cached(&self) -> Option<crate::game::status::StatusAggregate> {
        self.status_agg
    }

    fn set_status_aggregate_cache(&mut self, agg: crate::game::status::StatusAggregate) {
        self.status_agg = Some(agg);
    }
}

impl crate::network::units::StatusContainer for PlayerCombatState {
    fn status_effect(&self) -> i16 {
        self.status_effect
    }
    fn status_fields(
        &mut self,
    ) -> (
        &mut i16,
        &mut f32,
        &mut Vec<crate::game::status::ActiveStatus>,
    ) {
        (
            &mut self.status_effect,
            &mut self.status_duration,
            &mut self.statuses,
        )
    }
    fn statuses_ref(&self) -> &[crate::game::status::ActiveStatus] {
        &self.statuses
    }
    fn unit_type_id(&self) -> i16 {
        self.core_kind.unwrap_or(35)
    }
    fn status_team(&self) -> u8 {
        self.team
    }
    fn status_vitals(&mut self) -> (&mut f32, &mut f32) {
        (&mut self.health, &mut self.shield)
    }
    fn avatar_position(&self) -> Option<(f32, f32)> {
        self.core_kind.is_none().then_some((self.x, self.y))
    }
}

impl DynamicWorld {
    /// Keep the entity group's update order stable across DashMap shard layouts.
    /// Older saves and detached fixtures may lack registration metadata.
    pub(crate) fn active_unit_ids(&self) -> Vec<i32> {
        if self.enemies.is_empty() {
            return Vec::new();
        }
        let mut ids = self.unit_group_order.lock().snapshot();
        ids.retain(|id| self.enemies.contains_key(id));
        if ids.len() != self.enemies.len() {
            let known: std::collections::HashSet<_> = ids.iter().copied().collect();
            let mut missing: Vec<_> = self
                .enemies
                .iter()
                .map(|entry| *entry.key())
                .filter(|id| !known.contains(id))
                .collect();
            missing.sort_unstable();
            ids.extend(missing);
        }
        ids
    }

    /// Append `id` to `Groups.unit` order. No-op if already present (Java
    /// `Unit.add` returns early when `added` is set).
    pub fn register_unit_group(&self, id: i32) {
        self.try_register_unit(id);
    }

    pub(crate) fn try_register_unit(&self, id: i32) -> bool {
        let mut order = self.unit_group_order.lock();
        if !order.add(id) {
            return false;
        }
        self.strategy
            .synced
            .add(crate::state::strategy::sync::Member::Unit(id));
        true
    }

    pub(crate) fn next_entity_id(&self) -> i32 {
        self.strategy.synced.allocate(&self.next_enemy_id)
    }

    /// Save13 embeds units without IDs. Assign them after the world entities
    /// and reserve checkpoint IDs before any production can reuse them.
    pub(crate) fn restore_payload_ids(&self) {
        fn visit(
            cargo: &mut CarriedPayload,
            ids: &AtomicI32,
            group: &crate::state::strategy::sync::SyncGroup,
        ) {
            let unit = match cargo {
                CarriedPayload::Unit(unit) => unit,
                CarriedPayload::Build(build) => {
                    // A carrier or conveyor can hold a factory with another
                    // embedded unit. Placement must not expose ID zero.
                    if let Some(inner) = build.tile.payload.as_deref_mut() {
                        visit(inner, ids, group);
                    }
                    return;
                }
            };
            if unit.id <= 0 {
                unit.id = group.allocate(ids);
            }
            if let Some(order) = unit.stored_order.as_deref_mut() {
                order.unit_id = unit.id;
            }
            for payload in &mut unit.payloads {
                visit(payload, ids, group);
            }
        }
        fn highest(unit: &EnemyUnit) -> i32 {
            unit.payloads
                .iter()
                .map(highest_cargo_id)
                .fold(unit.id, i32::max)
        }
        fn highest_cargo_id(payload: &CarriedPayload) -> i32 {
            match payload {
                CarriedPayload::Unit(child) => highest(child),
                CarriedPayload::Build(build) => {
                    // A gun with no current burst still keeps its identity.
                    // Reserve it before a different gun queues a delayed shot.
                    note_building_generation(build.tile.generation);
                    build.tile.payload.as_deref().map_or(0, highest_cargo_id)
                }
            }
        }
        let held = self
            .tiles
            .iter()
            .filter_map(|tile| tile.payload.as_deref().map(highest_cargo_id))
            .max()
            .unwrap_or(0);
        let live = self
            .enemies
            .iter()
            .map(|unit| highest(&unit))
            .max()
            .unwrap_or(0);
        self.next_enemy_id
            .fetch_max(live.max(held).saturating_add(1), Ordering::Relaxed);
        for mut tile in self.tiles.iter_mut() {
            if let Some(cargo) = tile.payload.as_deref_mut() {
                visit(cargo, &self.next_enemy_id, &self.strategy.synced);
            }
        }
        for mut unit in self.enemies.iter_mut() {
            for payload in &mut unit.payloads {
                visit(payload, &self.next_enemy_id, &self.strategy.synced);
            }
        }
    }

    /// Resolve tethers only after both the buildings and the unit list exist.
    /// A drone may have one owner and must belong to that assembler's team.
    pub(crate) fn restore_assembler_drones(
        &self,
        bindings: Vec<(i32, crate::state::game_state::AssemblerDroneBind)>,
    ) {
        let mut restored = std::collections::HashMap::new();
        let mut assigned = std::collections::HashSet::new();
        for (position, mut bind) in bindings {
            let Some(team) = self
                .tiles
                .get(&position)
                .filter(|tile| matches!(tile.block, 393..=395))
                .map(|tile| tile.team)
            else {
                continue;
            };
            if restored.contains_key(&position) || !(0.0..=1.0).contains(&bind.progress) {
                continue;
            }
            bind.unit_ids.truncate(4);
            bind.unit_ids.retain(|id| {
                self.enemies.get(id).is_some_and(|unit| {
                    unit.unit_type == 63 && unit.team == team && unit.health > 0.0
                }) && assigned.insert(*id)
            });
            restored.insert(position, bind);
        }
        *self.game_state.extras.assembler_drones.lock() = restored;
    }

    /// Assembly-drone ids currently tethered to a UnitAssembler tile.
    pub(crate) fn assembler_drone_ids(&self, position: i32) -> Vec<i32> {
        self.game_state
            .extras
            .assembler_drones
            .lock()
            .get(&position)
            .map(|bind| bind.unit_ids.clone())
            .unwrap_or_default()
    }

    /// TypeIO building reference for a live BuildingTetherPayloadUnit.
    pub(crate) fn drone_building(&self, id: i32) -> i32 {
        self.game_state
            .extras
            .assembler_drones
            .lock()
            .iter()
            .find_map(|(&position, bind)| bind.unit_ids.contains(&id).then_some(position))
            .unwrap_or(-1)
    }

    /// Swap-remove `id` from `Groups.unit` order (unordered Seq).
    pub fn unregister_unit_group(&self, id: i32) {
        self.clear_unit_runtime(id);
        self.release_unit_slot(id);
    }

    pub(crate) fn clear_unit_runtime(&self, id: i32) {
        self.clear_unit_controller(id);
        crate::network::combat::mounts::remove(self, id);
        self.weapon_aims.remove(&(false, id));
    }

    /// Killing a flying unit retires its controller before the mounts
    /// and group slot disappear on impact. Return the building time
    /// accumulated on the chassis independently of its last controller.
    pub(crate) fn clear_unit_controller(&self, id: i32) -> f32 {
        self.strategy.units.remove(&id);
        self.game_state.extras.payload_transfers.remove(&id);
        let builder = self.game_state.extras.builders.remove(&id);
        self.game_state.extras.formation_slots.remove(&id);
        self.game_state.extras.entry_targets.remove(&id);
        self.game_state.extras.path_requests.remove(&id);
        self.mono_mining_targets.remove(&id);
        let logic = self.game_state.extras.logic_controls.remove(&id);
        // A native descent can still have transferred items on its last
        // turn. No further transfer can use a retired entity ID.
        self.game_state.extras.logic_transfer_times.remove(&id);
        self.game_state.extras.ground_contacts.remove(&id);
        builder
            .map(|(_, b)| b.credit)
            .or_else(|| logic.map(|(_, c)| c.build_credit))
            .unwrap_or_default()
    }

    pub(crate) fn release_unit_slot(&self, id: i32) {
        let mut order = self.unit_group_order.lock();
        if order.remove(id) {
            self.strategy
                .synced
                .remove(crate::state::strategy::sync::Member::Unit(id));
        }
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn core_position(&self) -> i32 {
        core_position_for_team(self, self.wave_rules.read().default_team)
    }

    pub fn core_max_health(&self) -> f32 {
        core_max_health_for_team(self, self.wave_rules.read().default_team)
    }

    pub fn team_build_plans(
        &self,
    ) -> parking_lot::RwLockReadGuard<'_, crate::engine::typeio::TeamBlocks> {
        self.team_build_plans.read()
    }

    pub fn set_team_build_plans(&self, plans: crate::engine::typeio::TeamBlocks) {
        *self.team_build_plans.write() = plans;
    }

    pub fn player_sessions(&self) -> &DashMap<i32, SessionPlayer> {
        &self.player_sessions
    }

    pub fn player_profiles(&self) -> &DashMap<String, PlayerCombatState> {
        &self.player_profiles
    }

    pub fn tiles(&self) -> &DashMap<i32, DynamicTile> {
        &self.tiles
    }

    pub fn enemies(&self) -> &DashMap<i32, EnemyUnit> {
        &self.enemies
    }

    pub fn players(&self) -> &DashMap<i32, PlayerCombatState> {
        &self.players
    }

    pub fn base_buildings(&self) -> &DashMap<i32, BaseBuildingState> {
        &self.base_buildings
    }

    pub fn building_commands(&self) -> &DashMap<i32, BuildingCommand> {
        &self.building_commands
    }

    pub fn unit_orders(&self) -> &DashMap<i32, UnitOrder> {
        &self.unit_orders
    }

    pub fn game_state(&self) -> &GameState {
        &self.game_state
    }

    pub fn save_path(&self) -> &Path {
        &self.save_path
    }

    pub fn network_template(&self) -> &[u8] {
        &self.network_template
    }
}

/// Identity for a building about to occupy `position`. Observes any live
/// occupant first so a same-tile replacement cannot collide with the
/// previous instance — including after a save/load that restored a high
/// generation onto a counter that had reset.
pub fn assign_new_building_generation(world: &DynamicWorld, position: i32) -> u64 {
    if let Some(tile) = world.tiles.get(&position) {
        note_building_generation(tile.generation);
    }
    next_building_generation()
}

/// Assigns a fresh instance id to `tile` (a newly created building).
pub fn stamp_new_building(world: &DynamicWorld, tile: &mut DynamicTile) {
    tile.generation = assign_new_building_generation(world, tile.position);
}

/// The persistence thread replies after committing the final snapshot.
pub type ShutdownReply = tokio::sync::oneshot::Sender<std::io::Result<u64>>;

/// The atomically shared `DynamicWorld` holder. The simulation, every client
/// connection and the console runtime reload the current world on each loop
/// iteration; `host` swaps the world in place so connected clients can be
/// re-streamed without restarting the server.
#[derive(Clone)]
pub struct WorldStore {
    /// Transport registrations outlive the current map, including /sync.
    pub(crate) registrations: crate::network::wire::registration::Registrations,
    pub(crate) snapshots: Arc<crate::network::wire::snapshots::Clock>,
    /// Swap or archive a sector between complete simulation frames. Nested
    /// acquisition is needed when the current tick rotates to another map.
    pub(crate) transition: Arc<parking_lot::ReentrantMutex<()>>,
    pub(crate) current: Arc<parking_lot::RwLock<Arc<DynamicWorld>>>,
    pub(crate) shutdown: Arc<parking_lot::Mutex<Option<ShutdownReply>>>,
}

impl WorldStore {
    pub fn new(world: DynamicWorld) -> Self {
        Self {
            current: Arc::new(parking_lot::RwLock::new(Arc::new(world))),
            snapshots: Arc::default(),
            registrations: Default::default(),
            transition: Arc::default(),
            shutdown: Arc::default(),
        }
    }

    /// Snapshot of the current world; the caller may hold the `Arc` across
    /// await points (no lock is retained).
    pub fn load(&self) -> Arc<DynamicWorld> {
        self.current.read().clone()
    }

    /// Atomically replaces the active world and returns the previous one.
    pub fn swap(&self, world: DynamicWorld) -> Arc<DynamicWorld> {
        let _boundary = self.transition.lock();
        std::mem::replace(&mut *self.current.write(), Arc::new(world))
    }
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct PlayerCombatState {
    /// Core selection runs at spawn. Changing team, moving between cores or
    /// upgrading a core must not turn an existing ship into a different type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub core_kind: Option<i16>,
    #[serde(default)]
    pub flag: f64,
    /// The separately synchronized core unit owns this hold. A possessed
    /// unit keeps its payloads in the ordinary entity table.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub payloads: Vec<CarriedPayload>,
    pub uuid: String,
    pub player_id: i32,
    pub unit_id: i32,
    pub x: f32,
    pub y: f32,
    pub health: f32,
    pub shield: f32,
    #[serde(default = "no_item")]
    pub status_effect: i16,
    #[serde(default, with = "crate::game::status::duration")]
    pub status_duration: f32,
    /// P0-06: authoritative `StatusEntry` collection. `status_effect` /
    /// `status_duration` remain a derived view of the first entry.
    #[serde(default)]
    pub statuses: Vec<crate::game::status::ActiveStatus>,
    #[serde(default)]
    pub dead: bool,
    #[serde(default)]
    pub respawn_timer: f32,
    /// Team of the player (1 = sharded, 2 = crux, 3 = malis, 4 = green,
    /// 5 = blue, 6 = neoplastic). Assigned by `NetServer.assignTeam` in PvP;
    /// survival/attack keep the default sharded team 1. Persisted so a
    /// reconnect keeps the player on their assigned team.
    #[serde(default = "default_player_team")]
    pub team: u8,
}

pub(crate) const fn default_player_team() -> u8 {
    1
}

#[derive(Clone, Debug)]
pub struct BaseBuildingState {
    pub position: i32,
    pub block: i16,
    pub team: u8,
    pub health: f32,
    pub occupied: Vec<i32>,
    /// Native starting items for a compact map entry. Production and
    /// checkpointing use the live tile after migration.
    pub inventory: Vec<(i16, i32)>,
}

#[derive(Clone)]
pub(crate) struct NavigationField {
    pub(crate) revision: u64,
    pub(crate) costs: Arc<crate::network::combat::enemy::NavigationGrid>,
}

pub(crate) struct EnemyNavigationTarget {
    pub(crate) building: Option<(i32, f32, f32)>,
    pub(crate) movement: (f32, f32),
}

pub(crate) fn core_tile(world: &DynamicWorld) -> (i16, i16) {
    (
        (world.core_position >> 16) as i16,
        world.core_position as i16,
    )
}

pub(crate) fn core_world(world: &DynamicWorld) -> (f32, f32) {
    let (x, y) = core_tile(world);
    (f32::from(x) * 8.0, f32::from(y) * 8.0)
}

/// Return a snapshot of every core owned by `team`, preserving registration order.
/// Legacy callers that construct only `cores` remain supported.
pub(crate) fn team_core_snapshot(world: &DynamicWorld, team: u8) -> Vec<TeamCore> {
    world
        .team_core_lists
        .get(&team)
        .map(|cores| cores.clone())
        .or_else(|| world.cores.get(&team).map(|core| vec![*core]))
        .unwrap_or_default()
}

/// Register a core without dropping another core owned by the same team.
pub(crate) fn register_team_core(world: &DynamicWorld, team: u8, core: TeamCore) {
    let mut entry = world.team_core_lists.entry(team).or_default();
    if let Some(existing) = entry
        .iter_mut()
        .find(|existing| existing.position == core.position)
    {
        *existing = core;
    } else {
        entry.push(core);
    }
    let representative = entry.first().copied();
    drop(entry);
    if let Some(representative) = representative {
        world.cores.insert(team, representative);
        let rules = world.wave_rules.read_recursive();
        world
            .strategy
            .core_order
            .register(team, rules.waves_enabled.then_some(rules.wave_team));
    }
}

/// Remove one core from a team. The remaining first core becomes the legacy
/// representative; unlike the old port this does not eliminate the team.
pub(crate) fn unregister_team_core(
    world: &DynamicWorld,
    team: u8,
    position: i32,
) -> Option<TeamCore> {
    let (removed, representative, empty) =
        if let Some(mut entry) = world.team_core_lists.get_mut(&team) {
            let removed = entry
                .iter()
                .position(|core| core.position == position)
                .map(|index| entry.remove(index));
            let representative = entry.first().copied();
            let empty = entry.is_empty();
            (removed, representative, empty)
        } else {
            (
                world
                    .cores
                    .get(&team)
                    .filter(|core| core.position == position)
                    .map(|core| *core),
                None,
                true,
            )
        };
    if empty {
        world.team_core_lists.remove(&team);
        world.cores.remove(&team);
        let wave_team = {
            let rules = world.wave_rules.read();
            rules.waves_enabled && rules.wave_team == team
        };
        if !wave_team
            && !world
                .tiles
                .iter()
                .any(|tile| tile.team == team && tile.position != position && tile.block > 0)
            && !world.base_building_templates.iter().any(|b| {
                b.team == team && b.position != position && !world.tiles.contains_key(&b.position)
            })
        {
            world.strategy.core_order.remove(team);
        }
    } else if let Some(representative) = representative {
        world.cores.insert(team, representative);
    }
    removed
}

pub(crate) fn core_position_for_team(world: &DynamicWorld, team: u8) -> i32 {
    team_core_snapshot(world, team)
        .first()
        .map(|core| core.position)
        .unwrap_or(world.core_position)
}

pub(crate) fn core_tile_for_team(world: &DynamicWorld, team: u8) -> (i16, i16) {
    let position = core_position_for_team(world, team);
    ((position >> 16) as i16, position as i16)
}

pub(crate) fn core_world_for_team(world: &DynamicWorld, team: u8) -> (f32, f32) {
    let (x, y) = core_tile_for_team(world, team);
    (f32::from(x) * 8.0, f32::from(y) * 8.0)
}

/// The legacy team-1 health mirror remains authoritative for old economy paths.
pub(crate) fn core_health_for_team(world: &DynamicWorld, team: u8) -> f32 {
    if team == 1 {
        return *world.game_state.core_health.read();
    }
    team_core_snapshot(world, team)
        .first()
        .map(|core| core.health)
        .unwrap_or_else(|| *world.game_state.core_health.read())
}

pub(crate) fn core_max_health_for_team(world: &DynamicWorld, team: u8) -> f32 {
    team_core_snapshot(world, team)
        .first()
        .map(|core| core.max_health)
        .unwrap_or(world.core_max_health)
}

/// Snapshot of teams that own at least one registered core, ascending.
pub(crate) fn registered_core_teams(world: &DynamicWorld) -> Vec<u8> {
    // Avoid allocating an iteration guard for every empty shard in
    // legacy worlds and after all of a map's cores have been removed.
    if world.cores.is_empty() && world.team_core_lists.is_empty() {
        return Vec::new();
    }
    let mut teams: Vec<u8> = world
        .team_core_lists
        .iter()
        .map(|entry| *entry.key())
        .collect();
    for entry in world.cores.iter() {
        if !teams.contains(entry.key()) {
            teams.push(*entry.key());
        }
    }
    teams.sort_unstable();
    teams
}

pub(crate) fn core_team_at_position(world: &DynamicWorld, position: i32) -> Option<u8> {
    for entry in world.team_core_lists.iter() {
        if entry.value().iter().any(|core| core.position == position) {
            return Some(*entry.key());
        }
    }
    world
        .cores
        .iter()
        .find(|entry| entry.value().position == position)
        .map(|entry| *entry.key())
}

#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize)]
pub struct EnemyUnit {
    pub id: i32,
    pub unit_type: i16,
    pub entity_class: u8,
    #[serde(default = "enemy_team")]
    pub team: u8,
    pub x: f32,
    pub y: f32,
    pub rotation: f32,
    pub health: f32,
    pub shield: f32,
    #[serde(default = "no_item")]
    pub status_effect: i16,
    #[serde(
        default = "permanent_status_duration",
        with = "crate::game::status::duration"
    )]
    pub status_duration: f32,
    /// P0-06: authoritative `StatusEntry` collection (official `Unit.statuses`).
    /// `status_effect`/`status_duration` remain the compatibility view of
    /// the FIRST entry. The wire still emits `i count + [s id + f dur]`.
    #[serde(default)]
    pub statuses: Vec<crate::game::status::ActiveStatus>,
    pub velocity_x: f32,
    pub velocity_y: f32,
    #[serde(default)]
    pub elevation: f32,
    #[serde(default)]
    pub payloads: Vec<CarriedPayload>,
    /// Mech chassis heading is independent of the weapon aim and payload rotation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mech_base_rotation: Option<f32>,
    /// Per-ability floats in content order, shared by Unit.write and writeSync.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ability_data: Vec<f32>,
    /// The entity holds its own TypeIO building reference. The instance
    /// generation distinguishes a replacement occupying the same tile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) tether: Option<Box<crate::network::units::tether::Binding>>,
    /// Private per-instance clocks. TypeIO serializes only Ability.data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) ability_runtime: Option<Box<crate::network::combat::abilities::Runtime>>,
    /// Logic flag (setflag via ucontrol flag; read by radar/sensor).
    #[serde(default)]
    pub flag: f64,
    /// Unit stack in the existing JSON list format. A zero count can
    /// retain the last item type. The legacy empty list implies copper.
    #[serde(default)]
    pub items: Vec<(i16, i32)>,
    /// Native trigger, beam and any weapons suspended during transport.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) restored_activity: Option<Box<crate::network::units::activity::Activity>>,
    /// Mining progress accumulator (ucontrol mine).
    #[serde(default)]
    pub mine_progress: f32,
    pub attack_reload: f32,
    #[serde(default)]
    pub secondary_attack_reload: f32,
    #[serde(default)]
    pub tertiary_attack_reload: f32,
    #[serde(default)]
    pub quaternary_attack_reload: f32,
    pub move_speed: f32,
    pub attack_damage: f32,
    pub attack_reload_time: f32,
    pub attack_range: f32,
    /// P0-01: who holds authority over this unit's controller
    /// ([`UnitAuthority`]); `unit_orders` alone never decides ownership.
    /// Defaults for JSON checkpoints written before the field existed.
    #[serde(default)]
    pub authority: UnitAuthority,
    /// P2-04: per-unit `BuilderComp.plans` (ConstructBuild queue).
    #[serde(default)]
    pub build_plans: Vec<UnitBuildPlan>,
    /// Official `StatusComp` transients — refreshed in `tick_statuses` only.
    #[serde(skip, default)]
    pub status_agg: Option<crate::game::status::StatusAggregate>,
    /// Official `@SyncLocal boolean updateBuilding` (default true).
    /// ClientSnapshot overwrites it for possessed units; disconnect clears it.
    #[serde(default = "default_update_building")]
    pub update_building: bool,
    /// Native elapsed age and lifetime. Fractional age loses precision
    /// when reconstructed from the countdown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) missile_clock: Option<crate::network::units::timed::MissileClock>,
    /// Remaining ticks for legacy JSON readers.
    #[serde(default)]
    pub missile_time: f32,
    #[serde(default)]
    pub missile_retarget: f32,
    #[serde(default, skip_serializing_if = "skip_session_lock")]
    pub(crate) missile_target: Option<crate::state::weapons::Lock>,
    /// Launcher ownership, retained separately from missile control authority.
    #[serde(default)]
    pub missile_shooter: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) missile_intent: Option<MissileIntent>,
    #[serde(default)]
    pub navanax_emp_reload: [f32; 2],
    #[serde(default)]
    pub navanax_emp_side: [bool; 2],
    #[serde(default)]
    pub navanax_lasers: [NavanaxLaserMount; 4],
    #[serde(default)]
    pub missile_source_position: Option<i32>,
    #[serde(default)]
    pub missile_source_generation: Option<u64>,
    /// The native Unit flag belongs to this body. Units created by logic,
    /// waves and AI builders can have a core ship type without this flag.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub spawned_by_core: bool,
    /// Official `Unit.drownTime` 0..1. Reaches 1 in deep liquid floors.
    #[serde(default)]
    pub drown_progress: f32,
    /// Only a detached unit owns a local command. Live units look up their
    /// order in the world. Payloads have no serialized entity ID in Save13.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stored_order: Option<Box<UnitOrder>>,
}

fn skip_session_lock(lock: &Option<crate::state::weapons::Lock>) -> bool {
    lock.is_none_or(|l| matches!(l.hit, ProjectileHit::Player(_)))
}

/// Independent Navanax plasma mounts. JSON carries the current beam ID
/// and search clock along with the ordered projectile group.
#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize)]
pub struct NavanaxLaserMount {
    pub reload: f32,
    pub rotation: f32,
    #[serde(default)]
    pub retarget: f32,
    #[serde(default, skip_serializing_if = "skip_session_lock")]
    pub(crate) target: Option<crate::state::weapons::Lock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beam: Option<i32>,
}

pub(crate) const fn default_update_building() -> bool {
    true
}

pub(crate) use crate::state::strategy::BuilderRef;
pub use crate::state::strategy::UnitBuildPlan;

impl EnemyUnit {
    pub(crate) fn dummy(&self) -> Option<crate::network::buildings::dummy::Meter> {
        self.tether
            .as_deref()?
            .dummy
            .as_ref()
            .filter(|_| self.unit_type == 64)
            .map(|c| c.read())
    }
    pub(crate) fn hit_size(&self) -> f32 {
        self.dummy().map_or_else(
            || crate::network::combat::unit_hit_size(self.unit_type),
            |d| d.size,
        )
    }

    /// BlockUnitUnit.add throws. A controlled turret is represented by a
    /// TypeIO tile reference, never a standalone entity in Groups.unit.
    pub(crate) fn block_unit(&self) -> bool {
        self.entity_class == 2
            || crate::game::unit_types::unit_stats(self.unit_type)
                .is_some_and(|s| s.entity_class == 2)
    }
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(untagged)]
#[allow(clippy::large_enum_variant)]
pub enum CarriedPayload {
    /// Untagged keeps old saves containing raw EnemyUnit objects readable.
    Unit(EnemyUnit),
    Build(CarriedBuildPayload),
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct CarriedBuildPayload {
    pub tile: DynamicTile,
    pub version: u8,
    pub sync: Vec<u8>,
}

#[cfg(test)]
impl CarriedPayload {
    pub(crate) fn test_wall(team: u8) -> CarriedPayload {
        CarriedPayload::Build(CarriedBuildPayload {
            tile: DynamicTile {
                block: 216,
                health: 80.,
                team,
                ..Default::default()
            },
            sync: Vec::new(),
            version: 0,
        })
    }
}

pub(crate) fn enemy_team() -> u8 {
    2
}

pub(crate) use crate::state::weapons::ProjectileHit;

/// A scheduled weapon shot, invisible to collision, interception and replay.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub(crate) struct PendingProjectile {
    pub(crate) remaining_ticks: f32,
    pub(crate) projectile: Projectile,
    pub(crate) angle: f32,
    /// Lateral mount offset, pattern angle offset, velocity scale.
    pub(crate) pattern: [f32; 3],
}

/// Aim retained by MissileAI when its shooter leaves the active groups.
/// A removed but living shooter still guides the missile.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug)]
pub(crate) struct MissileIntent {
    pub aim: (f32, f32),
    pub alive: bool,
}

/// A death round can outlive its missile. Keep the missile's own velocity
/// separate from the controller guiding secondary missiles.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug)]
pub(crate) struct MissileOwner {
    pub velocity: (f32, f32),
    pub multiplier: f32,
    pub shooter: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent: Option<MissileIntent>,
    pub position: Option<i32>,
    pub generation: Option<u64>,
}

/// Mutually exclusive Bullet.data variants used by the simulation.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default)]
pub(crate) enum BulletData {
    #[default]
    Empty,
    Missile(MissileOwner),
    Driver(crate::network::buildings::driver::Load),
}

/// Position, velocity and timers for a live bullet, including beam emitters.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug)]
pub(crate) struct BulletMotion {
    pub data: BulletData,
    /// Actual displacement across the last movement update, including drag and movers.
    pub delta: (f32, f32),
    /// A reflected bullet can override the multiplier of its content type.
    pub building_multiplier: Option<f32>,
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub age: f32,
    pub weave: f32,
    pub initial_angle: f32,
    pub timers: [f32; 3],
    /// Distance actually traversed by a ray after piercing and absorption.
    pub beam_length: f32,
    pub detonate: Option<f32>,
    pub just_spawned: bool,
    pub keep_alive: bool,
    /// ShootHelix scale, signed magnitude and phase offset.
    pub helix: Option<(f32, f32, f32)>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub(crate) struct Projectile {
    pub(crate) motion: Option<BulletMotion>,
    pub(crate) target_id: i32,
    /// Id of the unit that fired the projectile (used by allied SAP lifesteal).
    /// -1 for building-fired projectiles (turrets, alpha), which never lifesteal.
    pub(crate) shooter_id: i32,
    pub(crate) team: u8,
    pub(crate) bullet_id: i16,
    pub(crate) damage: f32,
    pub(crate) splash_damage: f32,
    pub(crate) splash_radius: f32,
    pub(crate) status_effect: i16,
    pub(crate) status_duration: f32,
    pub(crate) pierce_units: u8,
    pub(crate) pierce_buildings: u8,
    pub(crate) homing_range: f32,
    /// BulletType.homingPower for updateHoming steering: vanilla turns the
    /// bullet heading at most `homingPower * Time.delta * 50` degrees/tick.
    pub(crate) homing_power: f32,
    /// BulletType.homingDelay (JAR default -1f): updateHoming does nothing
    /// before the bullet has flown this many ticks (bullet.time gate).
    pub(crate) homing_delay: f32,
    /// BulletType.collidesAir / collidesGround / heals() for updateHoming.
    pub(crate) collides_air: bool,
    pub(crate) collides_ground: bool,
    pub(crate) heals: bool,
    pub(crate) enemy_target_position: Option<i32>,
    pub(crate) enemy_target_core: bool,
    pub(crate) apply_direct_on_impact: bool,
    pub(crate) armor_multiplier: f32,
    #[serde(with = "crate::game::status::duration")]
    pub(crate) remaining_ticks: f32,
    #[serde(with = "crate::game::status::duration")]
    pub(crate) total_ticks: f32,
    pub(crate) source_x: f32,
    pub(crate) source_y: f32,
    pub(crate) target_x: f32,
    pub(crate) target_y: f32,
    pub(crate) lifetime_scale: f32,
    pub(crate) source_position: Option<i32>,
    pub(crate) damage_interval: Option<f32>,
    pub(crate) damage_timer: f32,
    /// BulletComp.collided: a piercing projectile hits each body once.
    pub(crate) collided: Vec<ProjectileHit>,
    /// Original aim coordinates; negative components fall back to bullet position.
    pub(crate) aim_x: f32,
    pub(crate) aim_y: f32,
}

/// A ConstructBlock can be worked in either direction without replacing
/// its tile. Clearing the queue or restoring a save suspends partial work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BuildActivity {
    Place,
    Deconstruct,
    Idle,
}

#[derive(Clone, Debug)]
pub struct PendingBuild {
    pub(crate) activity: BuildActivity,
    pub(crate) position: i32,
    pub(crate) block: i16,
    pub(crate) previous_block: i16,
    pub(crate) rotation: u8,
    pub(crate) config: Vec<u8>,
    pub(crate) occupied: Vec<i32>,
    /// Team of the player who placed the plan (official plans belong to the
    /// player's team: `TeamData.plans`). Consumed requirements and the
    /// finished tile use this team; survival/attack is always 1.
    pub(crate) team: u8,
    pub(crate) builder: SessionPlayer,
    pub(crate) last_seen: std::time::Instant,
    pub(crate) assist_progress: f32,
    /// Remaining construction work in game ticks (SOL-003: advanced by the
    /// world loop at `delta` per tick, respecting pause and --tps, instead
    /// of wall-clock tokio timers).
    pub(crate) remaining_ticks: f32,
    /// assist_progress already applied toward remaining_ticks.
    pub(crate) applied_assist: f32,
}

#[derive(Clone, Debug)]
pub struct PendingBreak {
    pub(crate) position: i32,
    pub(crate) block: i16,
    pub(crate) occupied: Vec<i32>,
    pub(crate) dynamic: bool,
    /// Team that started the break. This is stable across mode/PvP team
    /// reassignment and owns both the plan removal and any eventual refund.
    pub(crate) team: u8,
    pub(crate) builder: SessionPlayer,
    pub(crate) last_seen: std::time::Instant,
    /// Remaining deconstruction work in game ticks (advanced by the loop).
    pub(crate) remaining_ticks: f32,
}

#[derive(Clone)]
pub struct PendingConnection {
    /// A one-shot, first-writer-wins request. A full snapshot queue cannot
    /// drop a kick or force it behind hundreds of obsolete data frames.
    pub disconnect: tokio::sync::watch::Sender<Option<crate::network::packets::KickReason>>,
    pub ip: IpAddr,
    /// Bounded server->client frame queue (P0-9): a slow consumer fills the
    /// queue, drops are counted, and the connection is torn down past the
    /// drop limit instead of letting the queue grow without bound.
    pub outbound: tokio::sync::mpsc::Sender<Vec<u8>>,
    pub udp_inbound: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    pub udp_endpoint: Arc<parking_lot::RwLock<Option<SocketAddr>>>,
    /// Shared server UDP socket for unreliable ArcNet sends (P0-12). Tests
    /// leave this `None` so routing falls back to the TCP outbound queue.
    /// `std::net` is used so simulation/broadcast can `send_to` without a
    /// Tokio poll (tokio `try_send_to` WouldBlocks until the socket is polled).
    pub udp_socket: Option<Arc<std::net::UdpSocket>>,
    pub player_name: Arc<parking_lot::RwLock<Option<String>>>,
    /// Total frames dropped because the outbound queue was full.
    pub outbound_drops: Arc<std::sync::atomic::AtomicU64>,
    /// Dropped frames that were marked critical (kicks, world restreams).
    pub critical_drops: Arc<std::sync::atomic::AtomicU64>,
    /// Round 74d develop: last measured framework keepalive RTT in ms
    /// (0 = never measured).
    pub last_keepalive_rtt_ms: Arc<std::sync::atomic::AtomicU64>,
    /// Round 74d develop: wall-clock millis of the last packet received
    /// from this client (0 = nothing yet).
    pub last_packet_epoch_ms: Arc<std::sync::atomic::AtomicU64>,
    /// Round 74g develop: frames currently queued in the bounded outbound
    /// channel (enqueue increments, the session's send loop decrements).
    pub outbound_queued: Arc<std::sync::atomic::AtomicU64>,
}

impl PendingConnection {
    pub(crate) fn disconnect(&self, reason: crate::network::packets::KickReason) -> bool {
        self.disconnect_after(reason, || {})
    }

    /// Only the winning request stages its own final notice and tells the
    /// other peers. No disk access or waiting for socket writes here.
    pub(crate) fn disconnect_after(
        &self,
        reason: crate::network::packets::KickReason,
        before: impl FnOnce(),
    ) -> bool {
        self.disconnect.send_if_modified(|value| {
            if value.is_some() {
                return false;
            }
            before();
            *value = Some(reason);
            true
        })
    }
}

#[derive(Debug)]
pub enum RuntimeCommand {
    /// Finish all prior operator commands before the last simulation snapshot.
    Shutdown(ShutdownReply),
    /// Stop accepting clients and retire confirmed and pending sessions.
    Stop(tokio::sync::oneshot::Sender<usize>),
    /// Read the active world's slot directory after earlier saves finish.
    ListSaves(tokio::sync::oneshot::Sender<std::io::Result<Vec<String>>>),
    Save(String),
    /// Export a native save using the pinned SaveVersion.
    SaveMsav(String),
    LoadMsav(String),
    Load(String),
    LoadAutosave,
    Kick {
        target: String,
        reason: crate::network::packets::KickReason,
    },
    Say(String),
    GameOver,
    Waves(Option<u32>),
    WaveTimer {
        value: f32,
        seconds: bool,
    },
    RunWave,
    FillItems(Option<String>),
    SpawnEnemy {
        unit: String,
        count: u32,
        x: Option<i16>,
        y: Option<i16>,
    },
    /// Hot-swaps the active map: builds a fresh world from the resolved MSAV,
    /// atomically replaces the shared world, persists the new state and
    /// re-streams every connected player (WorldDataBegin + new world stream).
    HostMap {
        map: String,
        mode: String,
    },
    /// Console `team <player> <team>`: assigns a connected player to a team
    /// (name or numeric id) and broadcasts the updated player snapshot.
    SetTeam {
        player: String,
        team: String,
    },
    /// Console `nextmap`: immediately advances the map rotation.
    NextMap,
    Campaign(crate::state::CampaignCommand),
    /// Console `pause` / `resume`: toggles `GameState.is_paused` directly
    /// (a manual pause is not overridden by the PvP auto-pause logic).
    Pause(bool),
    /// Console `mode <mode>`: switches GameMode and reconfigures world-level
    /// PvP state (re-assigns teams to connected players when entering PvP).
    SetMode {
        mode: String,
    },
    /// Oxide's legacy `rules teams` patch, distinct from `rules add teams`.
    PatchTeams(serde_json::Value),
    /// An absent value removes the override for subsequent plays.
    SetRule {
        key: String,
        value: Option<serde_json::Value>,
    },
}

#[derive(Clone)]
pub struct NetworkControl {
    pub(crate) sender: tokio::sync::mpsc::UnboundedSender<RuntimeCommand>,
}

impl NetworkControl {
    pub fn send(&self, command: RuntimeCommand) {
        if self.sender.send(command).is_err() {
            warn!("Network runtime is not available");
        }
    }
}

#[derive(Clone, Debug)]
pub struct ServerInfo {
    pub name: String,
    pub description: String,
    pub build: i32,
    pub version_type: String,
}

impl Default for ServerInfo {
    fn default() -> Self {
        Self {
            name: "Oxide".into(),
            description: "Mindustry server written in Rust".into(),
            build: crate::compat_target::CURRENT_PROTOCOL_BUILD,
            version_type: "official".into(),
        }
    }
}
