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
    pub id: i32,
    pub kind: i16,
    pub team: u8,
    pub x: f32,
    pub y: f32,
    pub stack: Option<Explosion>,
    pub cargo: Vec<CargoExplosion>,
}

#[derive(Debug)]
pub(crate) struct Wreck {
    pub unit: Remains,
    pub elevation: f32,
    pub vx: f32,
    pub vy: f32,
    pub drag: f32,
}

#[derive(Debug)]
pub(crate) enum DeathEffect {
    Reactor(i16),
    Ignite(i32),
    TileDamage {
        team: u8,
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

#[derive(Debug)]
pub(crate) struct Destruction {
    pub wrecks: Vec<Wreck>,
    pub effects: Vec<TimedEffect>,
    pub rand: ArcRand,
    pub next_lightning: i32,
}

impl Default for Destruction {
    fn default() -> Self {
        Self {
            wrecks: Vec::new(),
            effects: Vec::new(),
            rand: ArcRand::new(rand::random()),
            next_lightning: 0,
        }
    }
}
