//! Runtime state for unit and turret weapons. The wire format only carries firing,
//! aiming and rotation requests. Cooldown and burst timing stay local.
use crate::game::mounts::weapon_mounts;
use serde::{Deserialize, Serialize};

/// Position and movement used to lead a shot. LogicAI can keep a target
/// after that body has left the active groups.
#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
pub(crate) struct Target {
    pub point: (f32, f32),
    pub velocity: (f32, f32),
    pub radius: f32,
    pub elevation: f32,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProjectileHit {
    Player(i32),
    Unit(i32),
    Building(i32),
    Core(u8, i32),
}

/// Keep locks on the same building instance even if a different structure
/// is placed on the old origin between targeting intervals.
#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
pub(crate) struct Lock {
    pub hit: ProjectileHit,
    pub generation: u64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub(crate) struct Tracking {
    pub main: Option<Lock>,
    /// Last shape of the commanded body, even for weapons tracking other
    /// targets. Only used for the search immediately following its loss.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ordered: Option<(Lock, Target)>,
    /// Secondary target shared by all bomb racks, independent of aim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bomber: Option<Lock>,
    pub scan_time: f32,
    pub idle: f32,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub(crate) struct Command {
    pub aim: (f32, f32),
    pub shoot: bool,
    pub rotate: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub(crate) struct Mount {
    pub command: Command,
    pub lock: Option<Lock>,
    /// A logic coordinate is a mount target until the next automatic scan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logic_point: Option<(f32, f32)>,
    /// Pooled projectile reference, separate from the numeric flight ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logic_bullet: Option<i32>,
    pub rotation: f32,
    pub target_rotation: f32,
    pub reload: f32,
    pub idle: f32,
    pub target: Option<i32>,
    pub retarget: f32,
    pub warmup: f32,
    pub side: bool,
    pub charging: bool,
    pub barrel: i32,
    pub shots: i32,
    pub continuous: Option<i32>,
    pub last_length: f32,
    pub repair_strength: f32,
    pub repair_end: (f32, f32),
}

/// Time in the current support controller. The order can be replaced
/// without resetting weapon reloads or pending projectiles.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub(crate) struct Support {
    pub goal: Option<(f32, f32)>,
    pub scan_time: f32,
    pub danger_time: f32,
    pub threatened: bool,
    pub retreat: f32,
    pub idle: f32,
}

/// Navigation memory belongs to the active wave controller. It also
/// exists for units that follow an ally without any controllable mounts.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub(crate) struct WaveGuidance {
    pub leader: Option<i32>,
    /// Ally position and hit radius retained until the next escort scan.
    pub last_ally: Option<(i32, (f32, f32), f32)>,
    pub follow_scan: f32,
    pub anchor: Option<(f32, f32)>,
    pub stuck: f32,
    pub initialized: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub(crate) struct Armament {
    pub kind: i16,
    pub mounts: Vec<Mount>,
    pub turning_away: bool,
    pub tracking: Tracking,
    pub support: Support,
    pub guidance: WaveGuidance,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_command: Option<u8>,
}

impl Armament {
    /// Automatic beams and point defense do not set the unit's trigger.
    pub fn firing(&self) -> bool {
        self.mounts
            .iter()
            .zip(weapon_mounts(self.kind))
            .any(|(m, spec)| spec.controllable && m.command.shoot)
    }

    pub fn new(kind: i16) -> Self {
        let mounts = weapon_mounts(kind)
            .iter()
            .map(|w| Mount {
                rotation: w.base_rotation,
                ..Mount::default()
            })
            .collect();
        Self {
            kind,
            mounts,
            turning_away: false,
            tracking: Tracking::default(),
            support: Support::default(),
            guidance: WaveGuidance::default(),
            work_command: None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub(crate) struct ScheduledRound {
    pub unit: i32,
    pub kind: i16,
    pub mount: u8,
    pub delay: f32,
    pub offset: f32,
    pub spread: f32,
    pub helix: i8,
}

/// Delayed unit and building callbacks share submission order, including
/// multiple salvos that become due on the same tick.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum ScheduledShot {
    Unit(ScheduledRound),
    Turret(ScheduledBarrel),
    Arc(LaserArc),
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(crate) struct ScheduledBarrel {
    pub position: i32,
    pub generation: u64,
    pub barrel: crate::game::turrets::BarrelStats,
    #[serde(with = "crate::game::turrets::ammo_id")]
    pub ammo: &'static crate::game::turrets::OrdnanceStats,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(crate) struct LaserArc {
    pub parent: i32,
    pub kind: i16,
    pub at: (f32, f32),
    pub angle: f32,
    pub delay: f32,
}
