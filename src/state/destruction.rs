//! Transient effects that can outlive a removed unit. Their delays use the
//! simulation clock and stop while paused, just like pending weapon shots.

use crate::engine::arc_rand::ArcRand;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Explosion {
    /// A unit explosion excludes its own team. Payload buildings have no
    /// excluded team.
    pub ignore: Option<u8>,
    pub radius: f32,
    pub explosive: f32,
    pub fuel: f32,
    pub charge: f32,
}

#[derive(Debug)]
pub(crate) struct CargoExplosion {
    pub blast: Explosion,
    pub liquids: Vec<(i16, f32)>,
}

#[derive(Debug)]
pub(crate) struct Remains {
    pub spawned_by_core: bool,
    pub id: i32,
    pub kind: i16,
    pub team: u8,
    pub x: f32,
    pub y: f32,
    pub stack: Option<Explosion>,
    pub cargo: Vec<CargoExplosion>,
}

/// The unit index is rebuilt before movement. A landing can therefore
/// consume a physical projectile in the final collision pass of this tick.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FallingHitbox {
    pub id: i32,
    pub team: u8,
    pub kind: i16,
    pub previous: (f32, f32),
    pub position: (f32, f32),
    pub elevation: f32,
}

#[derive(Debug)]
pub(crate) struct Wreck {
    pub field_active: bool,
    pub field_scale: f32,
    pub tether: Option<(i32, u64)>,
    pub unit: Remains,
    pub previous: (f32, f32),
    pub health: f32,
    pub shield: f32,
    pub armor: f32,
    pub health_multiplier: f32,
    pub hittable: bool,
    pub elevation: f32,
    pub vx: f32,
    pub vy: f32,
    pub drag: f32,
}

#[derive(Debug)]
pub(crate) enum DeathEffect {
    RetireBuilding {
        position: i32,
        generation: u64,
    },
    RetireUnit {
        team: u8,
        id: i32,
    },
    Reactor(i16),
    Ignite(i32),
    TileDamage {
        team: Option<u8>,
        damage: f32,
        radius: f32,
    },
    Wave {
        ignore: Option<u8>,
        damage: f32,
        radius: f32,
    },
    Bolt {
        damage: f32,
        length: i32,
    },
    Fireball,
    Spill {
        liquid: i16,
        amount: f32,
        radius: i32,
    },
}

#[derive(Debug)]
pub(crate) struct TimedEffect {
    pub x: f32,
    pub y: f32,
    pub delay: f32,
    pub action: DeathEffect,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CoreLoss {
    pub team: u8,
    pub position: i32,
    pub block: i16,
    pub destroyed: bool,
}

#[derive(Debug)]
pub(crate) struct Destruction {
    pub wrecks: Vec<Wreck>,
    pub landed: Vec<FallingHitbox>,
    pub effects: Vec<TimedEffect>,
    pub lost_cores: Vec<CoreLoss>,
    pub rand: ArcRand,
    pub next_lightning: i32,
}

impl Default for Destruction {
    fn default() -> Self {
        Self {
            wrecks: Vec::new(),
            landed: Vec::new(),
            effects: Vec::new(),
            lost_cores: Vec::new(),
            rand: ArcRand::new(rand::random()),
            next_lightning: 0,
        }
    }
}
