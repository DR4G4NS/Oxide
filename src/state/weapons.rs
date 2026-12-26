//! Runtime state for unit weapons. The wire format only carries firing,
//! aiming and rotation requests. Cooldown and burst timing stay local.
use crate::game::mounts::weapon_mounts;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Command {
    pub aim: (f32, f32),
    pub shoot: bool,
    pub rotate: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Mount {
    pub command: Command,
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

#[derive(Clone, Debug)]
pub(crate) struct Armament {
    pub kind: i16,
    pub mounts: Vec<Mount>,
    pub last_position: Option<(f32, f32)>,
    pub turning_away: bool,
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
