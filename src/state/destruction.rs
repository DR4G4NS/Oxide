//! Transient effects that can outlive a removed unit. Their delays use the
//! simulation clock and stop while paused, just like pending weapon shots.

mod references;
use crate::engine::arc_rand::ArcRand;
pub(crate) use references::BulletSample;
use references::References;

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
    pub hittable: bool,
    pub id: i32,
    pub team: u8,
    pub kind: i16,
    pub previous: (f32, f32),
    pub position: (f32, f32),
    pub elevation: f32,
}

/// Only the transient fields missing from the ordinary unit record.
/// Native saves reconstruct these from the unit type and the core flag.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct Fall {
    pub id: i32,
    pub drag: f32,
    #[serde(default)]
    pub orphan: bool,
    #[serde(default)]
    pub controller_active: bool,
    /// A killed unit may regain health without clearing the death flag.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub healed: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Wreck {
    pub controller_active: bool,
    pub orphan: bool,
    pub field_active: bool,
    pub field_scale: f32,
    pub tether: Option<(i32, u64)>,
    /// Retain the body and its hold through the final network/save frame.
    pub unit: Box<crate::network::world::EnemyUnit>,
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

#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DeathEffect {
    /// A server publishes the captured core at the next Time.update.
    PublishCore {
        position: i32,
        block: i16,
        owner: u8,
    },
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

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub(crate) struct TimedEffect {
    pub x: f32,
    pub y: f32,
    pub delay: f32,
    pub action: DeathEffect,
}

#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize)]
pub(crate) struct CoreLoss {
    pub team: u8,
    pub position: i32,
    pub block: i16,
    pub destroyed: bool,
}

/// Pooled bullets retain their Arc Interval. Only the first three slots
/// participate in vanilla attacks. Slots 0 and 1 are also used by trails,
/// so an incoming beam can observe a timer left by an artillery shell.
#[derive(Default, Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct BulletTimers {
    free: Vec<[f32; 3]>,
    retired: Vec<[f32; 3]>,
    #[serde(default, skip_serializing_if = "References::is_empty")]
    pub references: References,
}

impl BulletTimers {
    // Arc Pools.get defaults to 5,000 free objects per class.
    const LIMIT: usize = 5000;
    pub(crate) fn valid(&self) -> bool {
        self.free.len() <= Self::LIMIT
            && self.retired.len() <= Self::LIMIT
            && self
                .free
                .iter()
                .chain(&self.retired)
                .flatten()
                .all(|v| v.is_finite())
    }
    pub(crate) fn valid_references(
        &self,
        next: i32,
        live: &std::collections::HashSet<i32>,
        known: impl Fn(i16) -> bool,
    ) -> bool {
        self.references
            .valid(next, live, self.free.len(), self.retired.len(), known)
    }

    pub fn retire(&mut self, id: i32, timers: [f32; 3], read: impl FnOnce() -> BulletSample) {
        let i = self.retired.len();
        self.references
            .retire(id, (i < Self::LIMIT).then_some(i), read);
        self.release(timers);
    }

    fn release(&mut self, timers: [f32; 3]) {
        if self.retired.len() < Self::LIMIT {
            self.retired.push(timers);
        }
    }
    pub fn next_frame(&mut self) -> bool {
        let sweep = self
            .references
            .recycle(self.free.len(), self.retired.len(), Self::LIMIT);
        self.free
            .extend(self.retired.drain(..).take(Self::LIMIT - self.free.len()));
        sweep
    }
    pub fn allocate(&mut self, id: i32) -> [f32; 3] {
        if !self.free.is_empty() {
            self.references.reuse(self.free.len() - 1, id);
        }
        self.take()
    }
    fn take(&mut self) -> [f32; 3] {
        self.free.pop().unwrap_or_default()
    }
}

/// Per instance. Untyped damage and self hits do not replace the
/// attacker. A just-captured core rejects hits with a source argument.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CoreAttacker {
    Team(u8),
    Captured,
}

#[derive(Debug)]
pub(crate) struct Destruction {
    pub timers: BulletTimers,
    pub wrecks: Vec<Wreck>,
    // The controller may search targets or emit shots without holding this
    // lock. Readers still see its last complete frame until the handoff.
    updating: Option<Wreck>,
    pub landed: Vec<FallingHitbox>,
    /// Deaths after an escort updated remain observable on its next turn.
    pub final_positions: [std::collections::HashMap<i32, (f32, f32)>; 2],
    pub effects: Vec<TimedEffect>,
    pub lost_cores: Vec<CoreLoss>,
    pub core_hits: std::collections::BTreeMap<i32, CoreAttacker>,
    pub rand: ArcRand,
    /// Input to PlayEvent for the independent sector replay. Never persisted.
    #[cfg(test)]
    pub weather_start: Option<(u64, u64)>,
    // Visible construction shares the generator even on a headless
    // server. The audio throttle uses elapsed real time across pauses.
    last_placement: Option<std::time::Instant>,
    pub next_lightning: i32,
}

impl Destruction {
    pub(crate) fn placement_pitch(&mut self, now: std::time::Instant) {
        let gap = self
            .last_placement
            .map(|last| now.saturating_duration_since(last).as_millis());
        if gap.is_some_and(|ms| ms < 32) {
            return;
        }
        self.last_placement = Some(now);
        if gap.is_none_or(|ms| ms >= 480) {
            self.rand.next_float();
        }
    }

    /// Collision code uses only `wrecks` to exclude the current body.
    pub(crate) fn visible_falls(&self) -> impl Iterator<Item = &Wreck> {
        self.wrecks.iter().chain(self.updating.iter())
    }

    pub(crate) fn begin_descent(&mut self, id: i32) -> Option<Wreck> {
        debug_assert!(self.updating.is_none());
        self.begin_fall_edit(id).map(|(_, body)| body)
    }

    pub(crate) fn begin_fall_edit(&mut self, id: i32) -> Option<(usize, Wreck)> {
        if self.updating.is_some() {
            return None;
        }
        let index = self.wrecks.iter().position(|body| body.unit.id == id)?;
        let body = self.wrecks.remove(index);
        self.updating = Some(body.clone());
        Some((index, body))
    }

    pub(crate) fn finish_descent(&mut self, next: Option<Wreck>) {
        debug_assert!(self.updating.is_some());
        self.updating = None;
        if let Some(body) = next {
            self.wrecks.push(body);
        }
    }
}

impl Default for Destruction {
    fn default() -> Self {
        Self {
            timers: BulletTimers::default(),
            wrecks: Vec::new(),
            updating: None,
            landed: Vec::new(),
            final_positions: Default::default(),
            effects: Vec::new(),
            lost_cores: Vec::new(),
            core_hits: Default::default(),
            rand: ArcRand::new(rand::random()),
            #[cfg(test)]
            weather_start: None,
            last_placement: None,
            next_lightning: 0,
        }
    }
}

#[test]
fn retired_bullets_are_reused_in_reverse_order_only_on_the_following_frame() {
    let mut pool = BulletTimers::default();
    for i in 1..=5001 {
        pool.release([i as f32; 3]);
    }
    assert_eq!(pool.take(), [0.; 3]);
    pool.next_frame();
    assert_eq!(pool.take(), [5000.; 3]);
    pool.release([5002.; 3]);
    pool.release([5003.; 3]);
    pool.next_frame();
    assert_eq!(pool.take(), [5002.; 3]);
    for i in (1..5000).rev() {
        assert_eq!(pool.take(), [i as f32; 3]);
    }
    assert_eq!(pool.take(), [0.; 3]);
}

#[cfg(test)]
mod placement_tests {
    use super::*;

    #[test]
    fn visible_construction_uses_wall_time_for_the_shared_random_stream() {
        let mut sample = Destruction::default();
        let mut expected = sample.rand.clone();
        let origin = std::time::Instant::now();
        for (at, draw) in [
            (0, true),
            (0, false),
            (31, false),
            (480, true),
            (512, false),
            (991, false),
            (1022, false),
            (1471, true),
            (1952, true),
        ] {
            sample.placement_pitch(origin + std::time::Duration::from_millis(at));
            if draw {
                expected.next_float();
            }
            assert_eq!(
                sample.rand.clone().next_long(),
                expected.clone().next_long(),
                "at {at}"
            );
        }
    }
}
