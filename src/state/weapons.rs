//! Runtime state for unit weapons. The wire format only carries firing,
//! aiming and rotation requests. Cooldown and burst timing stay local.
use crate::game::mounts::weapon_mounts;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProjectileHit {
    Player(i32),
    Unit(i32),
    Building(i32),
    Core(u8, i32),
}

/// Keep locks on the same building instance even if a different structure
/// is placed on the old origin between targeting intervals.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lock {
    pub hit: ProjectileHit,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Tracking {
    pub main: Option<Lock>,
    pub scan_time: f32,
    pub idle: f32,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Command {
    pub aim: (f32, f32),
    pub shoot: bool,
    pub rotate: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Mount {
    pub command: Command,
    pub lock: Option<Lock>,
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
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Support {
    pub goal: Option<(f32, f32)>,
    pub scan_time: f32,
    pub danger_time: f32,
    pub threatened: bool,
    pub retreat: f32,
    pub idle: f32,
}

#[derive(Clone, Debug)]
pub(crate) struct Armament {
    pub kind: i16,
    pub mounts: Vec<Mount>,
    pub last_position: Option<(f32, f32)>,
    pub turning_away: bool,
    pub tracking: Tracking,
    pub support: Support,
}

impl Armament {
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
            last_position: None,
            turning_away: false,
            tracking: Tracking::default(),
            support: Support::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ScheduledRound {
    pub unit: i32,
    pub kind: i16,
    pub mount: u8,
    pub delay: f32,
    pub offset: f32,
    pub spread: f32,
    pub helix: i8,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct LaserArc {
    pub parent: i32,
    pub kind: i16,
    pub at: (f32, f32),
    pub angle: f32,
    pub delay: f32,
}
