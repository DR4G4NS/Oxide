#![allow(dead_code)]

use dashmap::DashMap;
use parking_lot::{Mutex, RwLock};
use std::collections::HashMap;
use std::sync::atomic::{
    AtomicBool, AtomicI32, AtomicI64, AtomicU32, AtomicU64, AtomicU8, Ordering,
};
use std::sync::Arc;

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BuilderLead {
    Player(i32),
    Unit(i32),
    #[serde(skip)]
    Tower {
        position: i32,
        generation: u64,
    },
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default)]
pub(crate) struct Prebuild {
    pub collecting: Option<i16>,
    pub mining: bool,
    pub last_item: Option<i16>,
    pub ore: Option<i32>,
    pub beam: Option<i32>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum BuilderMode {
    #[default]
    Rebuild,
    Assist,
    Core,
    Prebuild,
}

/// Per-unit timers and leader locks for assist and rebuild orders.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, Default)]
pub(crate) struct BuilderState {
    pub mode: BuilderMode,
    pub prebuild: Prebuild,
    pub credit: f32,
    pub build_scan: f32,
    pub assist_scan: f32,
    pub primary: Option<BuilderLead>,
    pub blueprint: Option<i32>,
    pub player: Option<BuilderLead>,
    pub retreat: super::weapons::Support,
    pub boosting: Option<bool>,
}

#[derive(Debug, Default)]
pub(crate) struct CommandBatch {
    pub target: (f32, f32),
    pub ids: std::collections::HashSet<i32>,
    pub members: Vec<i32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PayloadTransfer {
    Load,
    Unload,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(crate) struct FormationSlot {
    pub original: (f32, f32),
    pub offset: (f32, f32),
    pub airborne: bool,
}

#[derive(Debug, Default, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(crate) struct PathRequest {
    pub unreachable: bool,
    pub goal: (i32, i32),
    #[serde(skip)]
    pub last_used: u64,
    /// In 160.9 the first lookup after a retarget may use the old gradient.
    pub previous_field: Option<usize>,
    pub began: f32,
    #[serde(skip)]
    pub revision: u64,
    pub ray_cell: Option<usize>,
    pub direct: bool,
    pub origin: Option<usize>,
    pub waypoint: Option<usize>,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct MotionSample {
    /// Set only during the current sample pass, cleared while retiring stale IDs.
    #[serde(skip)]
    pub sampled: bool,
    pub position: (f32, f32),
    pub delta: (f32, f32),
    pub walked: bool,
    pub previous_walk: bool,
    pub splash_distance: f32,
    pub splash_sampled: bool,
}

/// Mid-game simulation extras that do not belong on `WaveRules` (weather,
/// fog vision, map objectives, queued S→C Call packets, map-area clamp).
#[derive(Debug)]
pub struct WorldExtras {
    /// Immediate entity updates retire unsent periodic packets for the same world.
    pub(crate) snapshot_revision: RwLock<u64>,
    pub(crate) terrain_seed: Mutex<Option<i64>>,
    pub(crate) map_base: Mutex<Option<MapBase>>,
    pub(crate) campaign: Mutex<super::campaign::Campaign>,
    pub(crate) launches: Mutex<Vec<super::launch::Flight>>,
    /// Unit.add schedules cap removals for the next application turn.
    pub(crate) pending_cap_deaths: Mutex<Vec<i32>>,
    /// Each world owns the right to replace its checkpoint until a
    /// successful map switch retires it. An in-place restore advances it.
    pub(crate) save_epoch: Arc<Mutex<Option<u64>>>,
    pub(crate) destruction: Mutex<super::destruction::Destruction>,
    pub(crate) builders: DashMap<i32, BuilderState>,
    pub(crate) unit_motion: Mutex<HashMap<i32, MotionSample>>,
    pub(crate) power_meter: RwLock<super::power::Meter>,
    pub(crate) physics: Mutex<super::physics::Physics>,
    pub(crate) command_batches: Mutex<HashMap<(i32, u8), CommandBatch>>,
    pub(crate) payload_transfers: DashMap<i32, PayloadTransfer>,
    /// Destination and last observation of non-direct controller requests.
    pub(crate) path_requests: DashMap<i32, PathRequest>,
    /// Previous controller frame's payload target, keyed by building instance.
    pub(crate) entry_targets: DashMap<i32, (i32, u64)>,
    pub(crate) formation_slots: DashMap<i32, FormationSlot>,
    /// Late RegenProjector contributions carry into the first unsuppressed
    /// update of the next frame, scoped to one world.
    pub(crate) pending_regen: Mutex<HashMap<i32, f32>>,
    pub(crate) buildings: Mutex<super::physics::BuildingGroup>,
    /// Only 160.5 can retain one live ItemModule across a core team change.
    /// Serialized cores each receive a copy, so aliases end on map load.
    pub(crate) legacy_core_links: RwLock<HashMap<u8, u8>>,
    pub(crate) suppressed_core_effects: Mutex<std::collections::HashSet<i32>>,
    pub(crate) bullet_frame: Mutex<Option<super::physics::BulletFrame>>,
    pub(crate) projectile_order: Mutex<Vec<i32>>,
    pub(crate) weapons: DashMap<i32, super::weapons::Armament>,
    pub(crate) rounds: Mutex<Vec<super::weapons::ScheduledShot>>,
    pub(crate) weather: RwLock<super::weather::WeatherState>,
    pub pending_calls: Mutex<Vec<Vec<u8>>>,
    /// LExecutor.unitTimeouts is shared by all processors, keyed by unit.
    pub(crate) logic_transfer_times: DashMap<i32, f64>,
    /// Runtime fields of the current LogicAI instance, never shared
    /// between successive controllers of a unit.
    pub(crate) logic_controls: DashMap<i32, LogicControlState>,
    pub(crate) pending_mined_items: Mutex<Vec<MinedItem>>,
    /// Live terrain changes from processors and editor plans.
    pub floor_overrides: DashMap<i32, i16>,
    pub overlay_overrides: DashMap<i32, i16>,
    /// floorData, overlayData, extraData (big endian) at packed positions.
    pub(crate) terrain_data: DashMap<i32, [u8; 6]>,
    /// Terrain contact depends on the previous step for walkers and crawlers.
    pub(crate) ground_contacts: DashMap<i32, GroundContact>,
    pub limit_x: AtomicI32,
    pub limit_y: AtomicI32,
    pub limit_w: AtomicI32,
    pub limit_h: AtomicI32,
    /// GlobalVars.rand is shared by all processors. Serialize reads of
    /// the two words with draws, including concurrent network snapshots.
    logic_stream: Mutex<()>,
    pub rand_seed0: AtomicI64,
    pub rand_seed1: AtomicI64,
    /// Units queued for `kill_enemy` from domains that lack a `FrameEmit`.
    pub pending_unit_kills: Mutex<Vec<i32>>,
    /// Ground item stacks from unit death (audit M9). 159.7 `entities.json`
    /// has no serialized ItemEntity class, so these are server-side pickups.
    pub ground_items: Mutex<Vec<GroundItem>>,
    /// UnitAssembler tether: assembler tile position -> live assembly-drone
    /// ids plus the official `droneProgress` accumulator (`droneConstructTime`
    /// = 240 ticks). The drone entities themselves live in `enemies`.
    pub assembler_drones: Mutex<HashMap<i32, AssemblerDroneBind>>,
    /// Simulation clock (f32 bits) until which `WaveSpawner.isSpawning()` is true
    /// (121 ticks after `runWave`; ASTRA W06).
    pub spawner_until: AtomicU32,
}

/// Which part of the current ground movement has already run.
/// A standalone controller can integrate another step without the
/// status and drowning pass used by the full simulation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ContactPhase {
    Idle,
    Prepared,
    Integrated,
}

#[derive(Debug)]
pub(crate) struct GroundContact {
    pub phase: ContactPhase,
    pub slowdown: f32,
    pub deep_floor: i16,
    pub x: f32,
    pub y: f32,
    pub base_angle: f32,
    pub distance: f32,
    pub step_offset: (f32, f32),
    pub feet: Vec<(f32, f32)>,
    pub foot_groups: Vec<u8>,
    pub footfalls: Vec<(f32, f32)>,
    pub tracks_changed: bool,
}

/// Logic lookup results live on the controller and are indexed by
/// instruction identity (executor instance plus program counter).
#[derive(Clone, Copy, Debug)]
pub(crate) struct LocatedTarget {
    pub x: f32,
    pub y: f32,
    pub building: Option<i32>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug)]
pub(crate) struct LogicAim {
    pub unit: Option<i32>,
    /// Origin and generation distinguish a building from a later occupant
    /// of the same tile, even when both have the same position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub building: Option<(i32, u64)>,
    /// Separate from unit IDs and flight IDs. A processor reference
    /// follows the pooled object through reset and reuse.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bullet: Option<i32>,
    pub target: Option<super::weapons::Target>,
    pub shoot: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Default, Clone, Debug)]
pub(crate) struct LogicControlState {
    /// LogicAI movement, mining, boost, and weapon targets are independent.
    /// The existing UnitOrder stores only the movement part of new commands.
    pub mine_tile: Option<i32>,
    /// LExecutor reuses its plan. A break command only changes its position
    /// and flag, so a previous placement can still affect visual rotation.
    pub last_plan: Option<crate::state::strategy::UnitBuildPlan>,
    pub build_credit: f32,
    pub boost: bool,
    pub aim: Option<LogicAim>,
    pub shooting: bool,
    pub target_timer: f32,
    // Cache keys contain a program instance ID and expire on recompilation.
    #[serde(skip)]
    pub locates: HashMap<(u64, usize), Option<LocatedTarget>>,
    #[serde(skip)]
    pub radars: HashMap<(u64, usize), Option<i32>>,
}

impl LogicControlState {
    pub(crate) fn snapshot(&self) -> Self {
        Self {
            mine_tile: self.mine_tile,
            last_plan: self.last_plan.clone(),
            build_credit: self.build_credit,
            boost: self.boost,
            aim: self.aim,
            shooting: self.shooting,
            target_timer: self.target_timer,
            ..Default::default()
        }
    }

    pub fn tick(&mut self, delta: f32) {
        if self.target_timer > 0.0 {
            self.target_timer -= delta;
        } else {
            self.target_timer = 40.0;
            self.locates.clear();
            self.radars.clear();
        }
    }
}

/// Per-assembler AssemblerAI bind (UnitAssemblerBuild.units + droneProgress).
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct AssemblerDroneBind {
    pub unit_ids: Vec<i32>,
    pub progress: f32,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct MinedItem {
    /// The core avatar lives in the session table. Normal units keep
    /// their pending transfer when the controller changes.
    pub(crate) avatar: Option<i32>,
    pub(crate) remaining: f32,
    pub(crate) unit_id: i32,
    pub(crate) item: i16,
}

#[derive(Clone, Debug)]
pub struct GroundItem {
    pub x: f32,
    pub y: f32,
    pub item: i16,
    pub amount: i32,
    /// Remaining ticks (vanilla ItemComp.lifetime = 60*60*3).
    pub life: f32,
}

impl Default for WorldExtras {
    fn default() -> Self {
        Self {
            snapshot_revision: RwLock::default(),
            weather: Default::default(),
            pending_calls: Mutex::new(Vec::new()),
            logic_transfer_times: DashMap::new(),
            power_meter: Default::default(),
            logic_controls: DashMap::new(),
            pending_mined_items: Mutex::new(Vec::new()),
            terrain_seed: Mutex::default(),
            map_base: Mutex::default(),
            campaign: Mutex::default(),
            launches: Mutex::default(),
            pending_cap_deaths: Mutex::default(),
            save_epoch: Arc::new(Mutex::new(Some(0))),
            destruction: Mutex::default(),
            pending_regen: Mutex::default(),
            buildings: Mutex::default(),
            legacy_core_links: RwLock::default(),
            suppressed_core_effects: Mutex::default(),
            bullet_frame: Mutex::default(),
            projectile_order: Mutex::default(),
            builders: DashMap::new(),
            unit_motion: Mutex::default(),
            physics: Mutex::default(),
            command_batches: Mutex::default(),
            payload_transfers: DashMap::new(),
            path_requests: DashMap::new(),
            entry_targets: DashMap::new(),
            formation_slots: DashMap::new(),
            weapons: DashMap::new(),
            rounds: Mutex::default(),
            floor_overrides: DashMap::new(),
            overlay_overrides: DashMap::new(),
            terrain_data: DashMap::new(),
            ground_contacts: DashMap::new(),
            limit_x: AtomicI32::new(0),
            limit_y: AtomicI32::new(0),
            limit_w: AtomicI32::new(0),
            limit_h: AtomicI32::new(0),
            logic_stream: Mutex::new(()),
            rand_seed0: AtomicI64::new(0x9E37_79B9_7F4A_7C15u64 as i64),
            rand_seed1: AtomicI64::new(0xA076_1D64_78BD_642Fu64 as i64),
            pending_unit_kills: Mutex::new(Vec::new()),
            ground_items: Mutex::new(Vec::new()),
            assembler_drones: Mutex::new(HashMap::new()),
            spawner_until: AtomicU32::new(0),
        }
    }
}

impl WorldExtras {
    pub fn queue_call(&self, frame: Vec<u8>) {
        self.pending_calls.lock().push(frame);
    }

    pub fn take_calls(&self) -> Vec<Vec<u8>> {
        std::mem::take(&mut *self.pending_calls.lock())
    }

    pub fn rand_seeds(&self) -> (i64, i64) {
        let _lock = self.logic_stream.lock();
        self.read_stream()
    }

    fn read_stream(&self) -> (i64, i64) {
        (
            self.rand_seed0.load(Ordering::Relaxed),
            self.rand_seed1.load(Ordering::Relaxed),
        )
    }

    fn write_stream(&self, (a, b): (i64, i64)) {
        self.rand_seed0.store(a, Ordering::Relaxed);
        self.rand_seed1.store(b, Ordering::Relaxed);
    }

    pub(crate) fn restore_logic_random(&self, words: (i64, i64)) {
        let _lock = self.logic_stream.lock();
        self.write_stream(words);
    }

    pub(crate) fn logic_random(&self, scale: f64) -> f64 {
        let _lock = self.logic_stream.lock();
        let (a, b) = self.read_stream();
        let mut stream = crate::engine::arc_rand::ArcRand::from_state(a as u64, b as u64);
        let value = stream.next_double() * scale;
        let (a, b) = stream.state();
        self.write_stream((a as i64, b as i64));
        value
    }

    pub fn queue_unit_kill(&self, unit_id: i32) {
        self.pending_unit_kills.lock().push(unit_id);
    }

    pub fn take_unit_kills(&self) -> Vec<i32> {
        std::mem::take(&mut *self.pending_unit_kills.lock())
    }
}

/// A checkpoint contains tile edits relative to one base. Only catalog
/// keys and opaque, locally generated archive numbers are accepted on load.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MapBase {
    Embedded,
    Msav {
        length: u64,
        crc32: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        archive: Option<u64>,
    },
}

impl MapBase {
    pub(crate) fn of(bytes: Option<&[u8]>, archive: Option<u64>) -> Self {
        match bytes {
            None => Self::Embedded,
            Some(bytes) => Self::Msav {
                length: bytes.len() as u64,
                crc32: crc32fast::hash(bytes),
                archive,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(crate) struct MapStart {
    pub base: MapBase,
    pub mode: GameMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GameMode {
    Survival,
    Sandbox,
    Attack,
    Pvp,
    Editor,
}

impl GameMode {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "survival" => Self::Survival,
            "sandbox" => Self::Sandbox,
            "attack" => Self::Attack,
            "pvp" => Self::Pvp,
            "editor" => Self::Editor,
            _ => return None,
        })
    }
}

/// Official `GameStats` (GameStats.java): counters persisted in the save
/// meta ("stats" JSON) and shown on the game-over screen.
#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize)]
pub struct GameStats {
    /// Units destroyed outside the current default team.
    pub enemy_units_destroyed: u32,
    /// Total waves lasted.
    pub waves_lasted: u32,
    /// Friendly buildings fully built.
    pub buildings_built: u32,
    /// Friendly buildings fully deconstructed.
    pub buildings_deconstructed: u32,
    /// Friendly buildings destroyed.
    pub buildings_destroyed: u32,
    /// Production events on the current default team.
    pub units_created: u32,
    /// Record of blocks placed by count (block id -> count).
    pub placed_block_count: Vec<(i16, u32)>,
    /// Record of enemy blocks destroyed by count (block id -> count).
    pub destroyed_block_count: Vec<(i16, u32)>,
    /// Record of items that entered the core through transport blocks.
    pub core_item_count: Vec<(i16, u32)>,
}

impl GameStats {
    /// Bump a block counter, merging by block id (official ObjectIntMap).
    pub fn bump_block(counter: &mut Vec<(i16, u32)>, block: i16) {
        match counter.iter_mut().find(|(id, _)| *id == block) {
            Some((_, count)) => *count = count.saturating_add(1),
            None => counter.push((block, 1)),
        }
    }

    /// Add `amount` to a content counter (core-item ingress).
    pub fn bump_amount(counter: &mut Vec<(i16, u32)>, id: i16, amount: u32) {
        if amount == 0 {
            return;
        }
        match counter.iter_mut().find(|(existing, _)| *existing == id) {
            Some((_, count)) => *count = count.saturating_add(amount),
            None => counter.push((id, amount)),
        }
    }
}

#[derive(Clone)]
pub struct GameState {
    pub simulation_version: crate::compat_target::SimulationVersion,
    pub campaign_archive: Option<crate::engine::campaign_maps::CampaignArchive>,
    pub base_parts: Arc<crate::engine::base_parts::BaseParts>,
    pub is_hosting: Arc<AtomicBool>,
    pub is_paused: Arc<AtomicBool>,
    /// Rules.pvpAutoPause (158.1 default true): in PvP the game pauses while
    /// fewer than two teams have players connected.
    pub pvp_auto_pause: Arc<AtomicBool>,
    /// Whether the current pause was applied by the PvP auto-pause logic (so
    /// a manual `pause` is never overridden by the auto-resume).
    pub pvp_auto_paused: Arc<AtomicBool>,
    pub wave: Arc<AtomicU32>,
    pub wave_time: Arc<RwLock<f32>>,
    pub simulation_time: Arc<super::clock::SimulationClock>,
    pub enemies_count: Arc<AtomicU32>,
    pub game_over: Arc<AtomicBool>,
    /// A dedicated host owns the choice between reloading and closing.
    /// Standalone simulations keep immediate winner notifications.
    pub(crate) round_finished: Option<Arc<tokio::sync::Notify>>,
    pub core_health: Arc<RwLock<f32>>,
    pub mode: Arc<RwLock<GameMode>>,
    /// Effective rules-derived mode and optional label for both discovery transports.
    pub(crate) discovery_mode: Arc<RwLock<Option<(GameMode, String)>>>,
    /// Stable identity for saves and rotations, independent of color tags.
    pub map_name: Arc<RwLock<String>>,
    /// The editor title in the network map, also advertised over UDP.
    pub(crate) map_title: Arc<RwLock<Option<String>>>,
    pub players_count: Arc<AtomicU32>,
    pub core_items: Arc<RwLock<Vec<i32>>>,
    /// Per-team core item inventories (official `TeamData.items` — each
    /// team's core storage, synced across that team's cores). Team 1's
    /// canonical store REMAINS `core_items` (the legacy field used by ~56
    /// call sites); `team_items` lazily holds every OTHER team's inventory.
    /// In survival/attack there is a single player team (1) and `team_items`
    /// stays empty, so the existing `core_items` behavior is unchanged.
    pub team_items: Arc<DashMap<u8, Vec<i32>>>,
    /// Official GameStats (game-over statistics), persisted in the save.
    pub game_stats: Arc<RwLock<GameStats>>,
    /// Rules.infiniteResources (official ConstructBlock: building costs
    /// nothing). Mirrors `WaveRules.infinite_resources` for cheap access.
    pub infinite_resources: Arc<AtomicBool>,
    /// P0-7 strict mode: unsupported content (logic statements, spawn group
    /// units) fails with structured diagnostics and location instead of
    /// degrading silently to NoOp / being skipped. Off by default so vanilla
    /// maps keep loading; strict hosting rejects the map/program at load.
    pub strict_mode: Arc<AtomicBool>,
    /// P2: world-loop metrics (SOL-AUDIT P2: tick duration, scheduler lag
    /// and dropped outbound frames). The separate `TickEngine` measures its
    /// own fixed loop; these counters track the authoritative game loop.
    /// Number of world-loop iterations processed.
    pub world_ticks: Arc<AtomicU64>,
    /// Completed headless frames in the last sample, capped at the packet limit.
    pub(crate) server_tps: Arc<AtomicU8>,
    /// Duration of the most recent world-loop iteration, in microseconds.
    pub world_tick_us: Arc<AtomicU64>,
    /// Round 74d develop mode: periodic runtime diagnostics dump.
    pub develop_mode: Arc<AtomicBool>,
    /// Milliseconds between develop dumps.
    pub develop_interval_ms: Arc<AtomicU64>,
    /// World re-host events (host_map calls) since startup — the develop
    /// dump reports this to catch the "server keeps restarting" class of
    /// bugs (map rotation loops, repeated re-streams).
    pub host_map_events: Arc<AtomicU64>,
    /// Round 74d develop: microseconds of the last synchronous world
    /// snapshot build (the part of a save that runs on the tick).
    pub save_build_us: Arc<AtomicU64>,
    /// Round 74g develop: accumulated tick duration (us) for window
    /// averages between dumps.
    pub world_tick_us_sum: Arc<AtomicU64>,
    /// Longest world-loop iteration seen, in microseconds.
    pub world_tick_max_us: Arc<AtomicU64>,
    /// Total outbound frames dropped across connections (slow consumers).
    pub dropped_frames_total: Arc<AtomicU64>,
    /// Pending authoritative SetRules broadcast, e.g. after a sector invasion.
    pub rules_dirty: Arc<AtomicBool>,
    /// Fog/weather/objectives/queued Call packets (audit M11/M13–M19).
    pub extras: Arc<WorldExtras>,
}

impl Default for GameState {
    fn default() -> Self {
        Self::new()
    }
}

impl GameState {
    pub(crate) fn core_item_owner(&self, team: u8) -> u8 {
        if self.simulation_version == crate::compat_target::SimulationVersion::Previous {
            self.extras
                .legacy_core_links
                .read()
                .get(&team)
                .copied()
                .unwrap_or(team)
        } else {
            team
        }
    }

    pub fn initial_core_items() -> Vec<i32> {
        let mut items = vec![0; 22];
        items[0] = 100; // Rules.loadout: copper x100 in desktop 158.1.
        items
    }

    pub fn new() -> Self {
        Self {
            simulation_version: crate::compat_target::SimulationVersion::default(),
            campaign_archive: None,
            base_parts: Arc::default(),
            is_hosting: Arc::new(AtomicBool::new(false)),
            is_paused: Arc::new(AtomicBool::new(false)),
            pvp_auto_pause: Arc::new(AtomicBool::new(true)),
            pvp_auto_paused: Arc::new(AtomicBool::new(false)),
            wave: Arc::new(AtomicU32::new(1)),
            wave_time: Arc::new(RwLock::new(180.0)),
            simulation_time: Arc::default(),
            enemies_count: Arc::new(AtomicU32::new(0)),
            game_over: Arc::new(AtomicBool::new(false)),
            round_finished: None,
            core_health: Arc::new(RwLock::new(6000.0)),
            mode: Arc::new(RwLock::new(GameMode::Survival)),
            discovery_mode: Arc::new(RwLock::new(None)),
            map_name: Arc::new(RwLock::new("maze".to_string())),
            map_title: Default::default(),
            players_count: Arc::new(AtomicU32::new(0)),
            core_items: Arc::new(RwLock::new(Self::initial_core_items())),
            team_items: Arc::new(DashMap::new()),
            game_stats: Arc::new(RwLock::new(GameStats::default())),
            infinite_resources: Arc::new(AtomicBool::new(false)),
            strict_mode: Arc::new(AtomicBool::new(false)),
            world_ticks: Arc::new(AtomicU64::new(0)),
            server_tps: Arc::new(AtomicU8::new(0)),
            world_tick_us: Arc::new(AtomicU64::new(0)),
            develop_mode: Arc::new(AtomicBool::new(false)),
            develop_interval_ms: Arc::new(AtomicU64::new(5000)),
            host_map_events: Arc::new(AtomicU64::new(0)),
            save_build_us: Arc::new(AtomicU64::new(0)),
            world_tick_us_sum: Arc::new(AtomicU64::new(0)),
            world_tick_max_us: Arc::new(AtomicU64::new(0)),
            dropped_frames_total: Arc::new(AtomicU64::new(0)),
            rules_dirty: Arc::new(AtomicBool::new(false)),
            extras: Arc::new(WorldExtras::default()),
        }
    }

    pub fn start_hosting(&self, map: String, mode: GameMode) {
        self.extras.floor_overrides.clear();
        self.extras.overlay_overrides.clear();
        self.extras.terrain_data.clear();
        self.extras.logic_transfer_times.clear();
        self.extras.logic_controls.clear();
        self.extras.entry_targets.clear();
        self.extras.payload_transfers.clear();
        self.extras.builders.clear();
        self.extras.weapons.clear();
        self.extras.pending_regen.lock().clear();
        self.extras.bullet_frame.lock().take();
        self.extras.projectile_order.lock().clear();
        *self.extras.buildings.lock() = Default::default();
        self.extras.legacy_core_links.write().clear();
        self.extras.suppressed_core_effects.lock().clear();
        self.extras.rounds.lock().clear();
        self.extras.pending_mined_items.lock().clear();
        *self.map_name.write() = map;
        *self.map_title.write() = None;
        *self.mode.write() = mode;
        self.game_over.store(false, Ordering::Relaxed);
        *self.core_health.write() = 6000.0;
        *self.simulation_time.write() = 0.0;
        self.is_hosting.store(true, Ordering::SeqCst);
    }

    pub fn stop_hosting(&self) {
        self.is_hosting.store(false, Ordering::SeqCst);
    }

    pub fn is_active(&self) -> bool {
        self.is_hosting.load(Ordering::SeqCst) && !self.is_paused.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn p2_metrics_counters_start_at_zero_and_are_exposed() {
        // P2: world-loop metrics initialize to zero and the fields the
        // `status` command reads are present.
        let state = GameState::new();
        assert_eq!(state.world_ticks.load(Ordering::Relaxed), 0);
        assert_eq!(state.world_tick_us.load(Ordering::Relaxed), 0);
        assert_eq!(state.world_tick_max_us.load(Ordering::Relaxed), 0);
        assert_eq!(state.dropped_frames_total.load(Ordering::Relaxed), 0);
        state.world_ticks.fetch_add(7, Ordering::Relaxed);
        state.world_tick_max_us.fetch_max(1234, Ordering::Relaxed);
        assert_eq!(state.world_ticks.load(Ordering::Relaxed), 7);
        assert_eq!(state.world_tick_max_us.load(Ordering::Relaxed), 1234);
        // fetch_max never decreases.
        state.world_tick_max_us.fetch_max(100, Ordering::Relaxed);
        assert_eq!(state.world_tick_max_us.load(Ordering::Relaxed), 1234);
    }
}
