//! Optional parts of the common BuildingComp base, independent of the
//! subclass revision. A boost belongs to an instance and ends on replacement.
use serde::{Deserialize, Serialize};

/// Builder reference shared by the player's queue and construction events.
/// A proxy owned by a building is addressed by tile, even when the player's
/// avatar still has a valid entity ID.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum BuilderRef {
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

/// Consumption is sampled after the carrier's power graph has run. These
/// bytes stay frozen between samples, even if the power module changes.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct CarriedConsumption {
    pub power_ready: bool,
    pub efficiency: [u8; 2],
    /// A factory on the empty tile can still display its released unit.
    /// Its payload record mirrors the body with that ID in the unit group.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub released: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BuildingModifiers {
    pub time_scale: f32,
    pub remaining_ticks: f32,
    pub disabled_by: Option<i32>,
    /// Tile.changeBuild omits this instance from Groups.build even after
    /// leaving the editor. It can still accept input and join a power graph.
    pub editor_placed: bool,
    /// Eligibility sampled by the last updateConsumption. Fresh and native
    /// buildings start without a sample, even if fuel is already present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub power_ready: Option<bool>,
    /// The upgrade predicate sampled by the previous reconstructor turn.
    /// Native saves restore the payload and recompute this on the next turn.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub constructing: bool,
    /// Last updateConsumption for buildings without a subclass-specific
    /// cycle. The power graph can change before the next building turn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_efficiency: Option<f32>,
    pub visible_flags: u64,
    /// A stationary storage block has no update loop. Its base module
    /// retains the last efficiency sampled while inside a transporter.
    /// Conveyors consume these same base bytes once in their read step.
    pub storage_efficiency: [u8; 2],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub carried: Option<CarriedConsumption>,
    /// The last player-controlled unit to work on this particular site.
    /// A helper can finish the site later. The reference ends at reload.
    #[serde(skip)]
    pub last_builder: BuilderRef,
    /// ConstructBuild fixes its work duration at placement. Material
    /// prices and refunds still follow the current rules.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site_cost_multiplier: Option<f32>,
}

impl Default for BuildingModifiers {
    fn default() -> Self {
        Self {
            time_scale: 1.0,
            remaining_ticks: 0.0,
            disabled_by: None,
            editor_placed: false,
            power_ready: None,
            constructing: false,
            base_efficiency: None,
            visible_flags: 0,
            storage_efficiency: [0; 2],
            carried: None,
            last_builder: BuilderRef::None,
            site_cost_multiplier: None,
        }
    }
}

/// The remaining consumers have a specialized update, optional inputs
/// or a conditional shouldConsume. Those keep their own sample.
pub(crate) enum BaseDemand {
    Enabled,
    Power,
}

pub(crate) fn base_demand(block: i16) -> Option<BaseDemand> {
    use BaseDemand::*;
    Some(match block {
        // Construction sites, conductors, doors, unpowered transport, cores and utility blocks.
        5..=20
        | 206..=208
        | 239
        | 257..=261
        | 266
        | 267
        | 270
        | 272..=278
        | 282
        | 286..=291
        | 296
        | 298..=301
        | 305
        | 317
        | 318
        | 339..=344
        | 398..=401
        | 412..=419
        | 421..=425
        | 431..=433
        | 437..=439
        | 443
        | 446 => Enabled,
        // A direct, unbuffered power input is the only requirement.
        255 | 256 | 271 | 279 | 280 | 396 | 402 | 403 | 411 | 420 => Power,
        _ => return None,
    })
}

impl BuildingModifiers {
    pub(crate) fn read_efficiency(&mut self, block: i16, efficiency: [u8; 2]) {
        if base_demand(block).is_some() || matches!(block, 377..=383 | 386..=392 | 429) {
            self.base_efficiency = Some(f32::from(efficiency[0]) / 255.);
        }
        if matches!(block, 257 | 258 | 260 | 306 | 307 | 345..=348) {
            self.storage_efficiency = efficiency;
        }
    }

    pub fn is_default(&self) -> bool {
        Self {
            last_builder: BuilderRef::None,
            ..*self
        } == Self::default()
    }

    pub fn valid(self) -> bool {
        self.time_scale.is_finite()
            && self.time_scale >= 0.
            && self.remaining_ticks.is_finite()
            && self.remaining_ticks >= 0.
            && self
                .site_cost_multiplier
                .is_none_or(|v| v.is_finite() && v >= 0.)
            && self.base_efficiency.is_none_or(|n| (0. ..=1.).contains(&n))
    }

    pub fn apply_boost(&mut self, multiplier: f32, duration: f32) {
        if multiplier >= self.time_scale - 0.001 {
            self.remaining_ticks = self.remaining_ticks.max(duration);
        }
        self.time_scale = self.time_scale.max(multiplier);
    }

    pub fn apply_slowdown(&mut self, multiplier: f32, duration: f32) {
        if multiplier <= self.time_scale + 0.001 {
            self.remaining_ticks = self.remaining_ticks.max(duration);
        }
        self.time_scale = self.time_scale.min(multiplier);
    }

    pub fn update(&mut self, delta: f32) {
        self.remaining_ticks = (self.remaining_ticks - delta.max(0.)).max(0.);
        if self.remaining_ticks == 0. {
            self.time_scale = 1.;
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ProjectorStats {
    pub block: i16,
    pub mender: bool,
    pub reload: f32,
    pub range: f32,
    pub strength: f32,
    pub phase_boost: f32,
    pub phase_range_boost: f32,
    pub use_time: f32,
    pub has_boost: bool,
    pub item: i16,
    pub secondary: i16,
}

impl ProjectorStats {
    pub fn items(&self) -> impl Iterator<Item = i16> {
        [self.item, self.secondary]
            .into_iter()
            .filter(|&item| item >= 0)
    }
}

pub static PROJECTORS: &[ProjectorStats] =
    &include!(concat!(env!("OUT_DIR"), "/projector_stats.rs"));

pub fn projector(block: i16) -> Option<&'static ProjectorStats> {
    PROJECTORS.iter().find(|s| s.block == block)
}

/// Initialized distribution registry. Speed is the raw value of each
/// subclass (belt distance per tick or ticks per item for ducts and routers).
#[derive(Clone, Copy, Debug)]
pub struct TransportStats {
    pub block: i16,
    pub rotate: bool,
    pub speed: f32,
    pub capacity: i32,
    pub buffer: usize,
    pub range: i32,
    pub transport_time: f32,
    pub base_efficiency: f32,
    pub recharge: f32,
    pub output_router: bool,
    pub push_units: bool,
}

static TRANSPORT: &[TransportStats] = &include!(concat!(env!("OUT_DIR"), "/transport_stats.rs"));
static PREVIOUS_TRANSPORT: &[TransportStats] =
    &include!(concat!(env!("OUT_DIR"), "/transport1605_stats.rs"));

pub fn transport_version(
    block: i16,
    version: crate::compat_target::SimulationVersion,
) -> Option<&'static TransportStats> {
    let rows = if version == crate::compat_target::SimulationVersion::Previous {
        PREVIOUS_TRANSPORT
    } else {
        TRANSPORT
    };
    let index = rows.binary_search_by_key(&block, |s| s.block).ok()?;
    rows.get(index)
}

pub fn transport(block: i16) -> Option<&'static TransportStats> {
    transport_version(block, crate::compat_target::SimulationVersion::Current)
}

/// Initialized parameters of the item launcher and both payload launchers.
#[derive(Clone, Copy, Debug)]
pub struct DriverStats {
    pub block: i16,
    pub range: f32,
    pub rotate_speed: f32,
    pub reload: f32,
    pub capacity: i32,
    pub minimum: i32,
    pub translation: f32,
    pub bullet_speed: f32,
    pub bullet_lifetime: f32,
    pub charge_time: f32,
    pub knockback: f32,
    pub max_payload_size: f32,
    pub payload_speed: f32,
    pub payload_rotate_speed: f32,
    pub delay: f32,
}
static DRIVERS: &[DriverStats] = &include!(concat!(env!("OUT_DIR"), "/driver_stats.rs"));
pub fn driver(block: i16) -> Option<&'static DriverStats> {
    DRIVERS.iter().find(|d| d.block == block)
}

/// Initialized payload movement, material handling and transfer limits.
#[derive(Clone, Copy, Debug)]
pub struct PayloadStats {
    pub block: i16,
    pub speed: f32,
    pub rotate_speed: f32,
    pub rotate: bool,
    pub payload_limit: f32,
    pub move_time: f32,
    pub move_force: f32,
    pub push_units: bool,
    pub invert: bool,
    pub load_time: f32,
    pub item_rate: i32,
    pub liquid_rate: f32,
    pub power_rate: f32,
    pub power_dynamic: bool,
    pub offload_speed: i32,
    pub build_speed: f32,
    pub min_size: i32,
    pub maximum_size: i32,
    pub deconstruct_speed: f32,
    pub dump_rate: i32,
    pub item_buffer: i32,
    pub base_power: f32,
    pub accepts_payload: bool,
    pub outputs_payload: bool,
}
static PAYLOADS: &[PayloadStats] = &include!(concat!(env!("OUT_DIR"), "/payload_stats.rs"));
pub fn payload(block: i16) -> Option<&'static PayloadStats> {
    let index = PAYLOADS.binary_search_by_key(&block, |s| s.block).ok()?;
    PAYLOADS.get(index)
}

/// Constructor.canProduce for a live world, with planet and visibility
/// evaluated separately. Banned blocks depend on the current map.
#[derive(Clone, Copy, Debug)]
pub struct ConstructionStats {
    pub block: i16,
    pub producer: i16,
    pub serpulo: bool,
    pub erekir: bool,
    pub normal: bool,
    pub sandbox: bool,
    pub fog: bool,
    pub editor: bool,
    pub build_time: f32,
}
pub static CONSTRUCTION: &[ConstructionStats] =
    &include!(concat!(env!("OUT_DIR"), "/construction_stats.rs"));

pub fn construction(producer: i16, block: i16) -> Option<&'static ConstructionStats> {
    let index = CONSTRUCTION
        .binary_search_by_key(&block, |s| s.block)
        .ok()?;
    CONSTRUCTION.get(index).filter(|s| s.producer == producer)
}

/// Visible block and unit options in a payload source. Unit environment and
/// bans are evaluated against the active world.
#[derive(Clone, Copy, Debug)]
pub struct SourceStats {
    pub kind: u8,
    pub content: i16,
    pub serpulo: bool,
    pub erekir: bool,
    pub normal: bool,
    pub sandbox: bool,
    pub fog: bool,
    pub lighting: bool,
    pub editor: bool,
    pub privileged: bool,
}
pub static SOURCES: &[SourceStats] = &include!(concat!(env!("OUT_DIR"), "/source_stats.rs"));

pub fn source(kind: u8, content: i16) -> Option<&'static SourceStats> {
    let index = SOURCES
        .binary_search_by_key(&(kind, content), |s| (s.kind, s.content))
        .ok()?;
    SOURCES.get(index)
}

/// The liquid amount is a rate for launches and a reservoir requirement for arrivals.
#[derive(Clone, Copy, Debug)]
pub struct PadStats {
    pub block: i16,
    pub duration: f32,
    pub cooldown: f32,
    pub mixed: bool,
    pub liquid: i16,
    pub amount: f32,
}

static PADS: &[PadStats] = &include!(concat!(env!("OUT_DIR"), "/pad_stats.rs"));

pub fn pad(block: i16) -> Option<&'static PadStats> {
    PADS.iter().find(|s| s.block == block)
}

#[derive(Clone, Copy)]
pub(crate) struct ForceStats {
    pub block: i16,
    pub sides: u8,
    pub rotation: f32,
    pub radius: f32,
    pub health: f32,
    pub phase_radius: f32,
    pub phase_health: f32,
    pub phase_period: f32,
    pub phase_item: i16,
    pub cooldown: f32,
    pub broken_cooldown: f32,
    pub coolant_boost: f32,
    pub coolant_rate: f32,
    pub crash_multiplier: f32,
}

pub(crate) const FORCE: ForceStats = include!(concat!(env!("OUT_DIR"), "/force_stats.rs"))[0];

#[derive(Clone, Copy)]
pub(crate) struct ShockwaveStats {
    pub block: i16,
    pub range: f32,
    pub reload: f32,
    pub damage: f32,
    pub falloff: f32,
    pub interval: f32,
    pub cooldown: f32,
    pub power: f32,
    pub capacity: f32,
    pub liquid: i16,
    pub rate: f32,
}
pub(crate) const SHOCKWAVE: ShockwaveStats =
    include!(concat!(env!("OUT_DIR"), "/shockwave_stats.rs"))[0];

#[derive(Clone, Copy)]
pub(crate) struct RegenStats {
    pub block: i16,
    pub side: f32,
    pub percent: f32,
    pub multiplier: f32,
    pub period: f32,
    pub chance: f32,
    pub power: f32,
    pub capacity: f32,
    pub liquid: i16,
    pub rate: f32,
    pub item: i16,
    pub amount: i32,
}
pub(crate) const REGEN: RegenStats = include!(concat!(env!("OUT_DIR"), "/regen_stats.rs"))[0];

#[derive(Clone, Copy)]
pub(crate) struct DoorStats {
    pub block: i16,
    pub period: f32,
    pub margin: f32,
}

pub(crate) const AUTO_DOOR: DoorStats = include!(concat!(env!("OUT_DIR"), "/door_stats.rs"))[0];

#[derive(Clone, Copy, Debug)]
pub(crate) struct RepairStats {
    pub block: i16,
    pub radius: f32,
    pub heal: f32,
    pub power: f32,
    pub capacity: f32,
    pub liquid: i16,
    pub rate: f32,
    pub coolant: f32,
    pub refresh: f32,
    pub period: f32,
}

pub(crate) const REPAIR_STATIONS: &[RepairStats] =
    &include!(concat!(env!("OUT_DIR"), "/repair_stats.rs"));

pub(crate) fn repair_station(block: i16) -> Option<&'static RepairStats> {
    REPAIR_STATIONS.iter().find(|s| s.block == block)
}
