//! Transient state of each team's squad controller. Explicit movement orders
//! are stored on the ordinary command path and survive independently of it.
mod health;
pub(crate) mod previews;
pub(crate) mod sync;
use dashmap::DashMap;
use std::collections::{HashMap, HashSet};

#[derive(Debug)]
pub(crate) struct Joining {
    pub player_id: i32,
    pub uuid: String,
    pub team: u8,
    pub reload: Option<Box<Reload>>,
}

/// A new world resets the pilot's body but retains the connection,
/// input sequence and elapsed respawn delay.
#[derive(Debug)]
pub(crate) struct Reload {
    pub player: crate::network::world::SessionPlayer,
    pub remaining: f32,
}

#[derive(Debug, Default)]
pub(crate) struct Strategy {
    /// Pathfinder's nearSolid flags for the neighbors of retired walls.
    /// A full map load or repacking that cell clears the stale bit.
    pub near_solid: parking_lot::RwLock<HashSet<usize>>,
    /// A complete footprint index includes cleared multiblocks. None
    /// indicates a map which has not been indexed since its last load.
    pub indexed_deletions: parking_lot::RwLock<Option<HashMap<i32, i32>>>,
    /// Immutable geometry of the original map. The live compatibility
    /// registry only removes entries or restores a subset of these origins.
    /// Worlds constructed without a map retain the unindexed lookup.
    pub base_origins: Option<HashMap<i32, i32>>,
    /// The two Serpulo replacement floors seen by BlockIndexer.
    pub capture_floors: std::sync::atomic::AtomicU8,
    pub core_order: CoreOrder,
    /// Persistent membership order of buildings used for equal-cost shots.
    pub target_sites: parking_lot::RwLock<Option<crate::network::units::nearby::sites::Buildings>>,
    /// A once-populated map cannot fall back to a fictitious legacy core.
    pub map_has_cores: bool,
    pub logic_roster: parking_lot::RwLock<Option<crate::logic::roster::Roster>>,
    /// Teams.present is refreshed only on an unpaused update. The core
    /// list itself can still change between that sample and a state packet.
    pub present_teams: parking_lot::RwLock<Option<[bool; 256]>>,
    /// Environment sampled once before the entity pass. Buildings in
    /// the same frame observe it even if the last weather entity expires.
    pub frame_environment: parking_lot::Mutex<Option<[f32; 7]>>,
    /// A carried Regen Projector may have committed the shared repairs
    /// before the first placed projector in the same simulation update.
    pub carried_regen: std::sync::atomic::AtomicBool,
    pub frame_hostiles: parking_lot::Mutex<Option<u32>>,
    pub winner: parking_lot::Mutex<Option<u8>>,
    pub activity: parking_lot::Mutex<super::administration::hosting::Activity>,
    pub health: health::HealthChanges,
    pub synced: sync::SyncGroup,
    pub motion: DashMap<i32, crate::network::units::interpolation::Motion>,
    pub previews: DashMap<i32, previews::Preview>,
    /// Player IDs that have received this world's initial block replay.
    /// A fresh map starts empty even when it retains the entire roster.
    pub block_ready: parking_lot::Mutex<HashSet<i32>>,
    /// Each unit ID is reserved while its owner streams the world.
    /// It has no simulated body or persisted profile until ConnectConfirm.
    pub joining: parking_lot::Mutex<HashMap<i32, Joining>>,
    pub player_order: parking_lot::Mutex<Vec<i32>>,
    /// Shared across sessions rejoining after a hot map change.
    pub host_map: std::sync::OnceLock<std::sync::Arc<crate::network::world::StreamMap>>,
    /// None retains the original marker bytes. An empty live map means
    /// processors removed all original markers.
    pub markers: parking_lot::RwLock<Option<crate::engine::world_stream::markers::Map>>,
    pub locales: std::sync::OnceLock<HashMap<String, String>>,
    pub fog: parking_lot::RwLock<crate::game::fog::Fog>,
    pub commanders: DashMap<u8, Commander>,
    pub bases: parking_lot::Mutex<HashMap<u8, Base>>,
    pub units: DashMap<i32, Orders>,
    pub player_plans: DashMap<i32, PlayerQueue>,
}

/// One entry of a unit's `BuilderComp.plans` queue (place or break).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct UnitBuildPlan {
    pub breaking: bool,
    pub position: i32,
    pub block: i16,
    pub rotation: u8,
    #[serde(default)]
    pub config: Vec<u8>,
}

/// Builder reference shared by the player's queue and construction events.
/// A proxy owned by a building is addressed by tile, even when the player's
/// avatar still has a valid entity ID.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum BuilderRef {
    #[default]
    None,
    Building(i32),
    Unit(i32),
}

impl From<i32> for BuilderRef {
    fn from(id: i32) -> Self {
        // Core ships in existing saves can have signed IDs.
        // Only the explicit no-unit sentinel means there is no builder.
        if id == -1 {
            Self::None
        } else {
            Self::Unit(id)
        }
    }
}

/// The client replaces the visible plans on every snapshot. Only the
/// controlled body owns work time. Neither the identity nor this transient
/// queue is transferred by world saves or possession changes.
#[derive(Clone, Debug, Default)]
pub(crate) struct PlayerQueue {
    pub player: i32,
    pub body: BuilderRef,
    pub team: u8,
    pub updating: bool,
    pub credit: f32,
    pub plans: Vec<UnitBuildPlan>,
    pub initialized: HashSet<(bool, i32)>,
    pub stalled: HashSet<(bool, i32)>,
}

/// Teams.active breaks exact ties in polygon core protection. Crux is
/// initialized before map buildings register, including in non-wave games.
#[derive(Debug)]
pub(crate) struct CoreOrder(parking_lot::Mutex<Vec<u8>>);

impl Default for CoreOrder {
    fn default() -> Self {
        Self(parking_lot::Mutex::new(vec![2]))
    }
}

impl CoreOrder {
    pub fn snapshot(&self) -> Vec<u8> {
        self.0.lock().clone()
    }

    pub fn reset(&self, teams: &[u8]) {
        let mut order = self.0.lock();
        order.clear();
        for &team in teams {
            if !order.contains(&team) {
                order.push(team);
            }
        }
    }

    pub fn register(&self, team: u8, wave: Option<u8>) {
        let mut order = self.0.lock();
        if !order.contains(&team) {
            order.push(team);
            // Teams.updateEnemies includes a live wave team even before
            // its first core registers, including non-Crux wave teams.
            if let Some(enemy) = wave.filter(|id| !order.contains(id)) {
                order.push(enemy);
            }
        }
    }

    pub fn remove(&self, team: u8) {
        self.0.lock().retain(|&owner| owner != team);
    }

    pub fn sort(&self, teams: &mut [u8]) {
        self.sort_by_team(teams, |team| *team);
    }

    pub fn sort_by_team<T>(&self, values: &mut [T], team: impl Fn(&T) -> u8) {
        if values.len() < 2 {
            return;
        }
        let order = self.0.lock();
        let mut ranks = [usize::MAX; 256];
        for (i, &team) in order.iter().enumerate() {
            ranks[usize::from(team)] = i;
        }
        drop(order);
        values.sort_by_key(|v| ranks[usize::from(team(v))]);
    }
}

#[derive(Debug, Default)]
pub(crate) struct Base {
    pub last_spawn: f32,
    pub refresh: f32,
    pub step: f32,
    pub started: bool,
    pub recovered_plans: bool,
    pub scanning: bool,
    pub cursor: Option<(i32, i32)>,
    pub steps: i32,
    pub corridor: HashSet<i32>,
    pub path_progress: HashSet<i32>,
}

#[derive(Debug, Default)]
pub(crate) struct Commander {
    pub last_update: f32,
    pub last_spawn: f32,
    pub damaged: HashMap<i32, i16>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Defense {
    Position(f32, f32),
    Target(u8, i32),
}

#[derive(Debug, Default)]
pub(crate) struct Orders {
    pub defense: Option<Defense>,
    pub unreachable: HashSet<i32>,
}
