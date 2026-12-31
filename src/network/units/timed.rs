//! TimedKill counts the elapsed ticks of this body. The remaining
//! lifetime stays available to checkpoints from before the dual profiles.
use crate::network::world::EnemyUnit;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(crate) struct MissileClock {
    pub lifetime: f32,
    pub age: f32,
    /// The controller uses the world's visible clock, independent of the
    /// unit's elapsed age. Native unit bodies omit controller intervals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_time: Option<f32>,
}

impl MissileClock {
    pub fn new(lifetime: f32, age: f32) -> Self {
        Self {
            lifetime,
            age,
            scan_time: None,
        }
    }

    pub fn remaining(self) -> f32 {
        self.lifetime - self.age
    }

    /// A missile moves using its old age. Expiry runs after that movement.
    pub fn advance(mut self, unit: &mut EnemyUnit, delta: f32) -> bool {
        self.age = (self.age + delta.max(0.)).min(self.lifetime);
        unit.missile_time = self.remaining();
        unit.missile_clock = Some(self);
        self.age >= self.lifetime
    }
}

impl EnemyUnit {
    pub(crate) fn timed_kill(&self) -> MissileClock {
        self.missile_clock.unwrap_or_else(|| {
            let lifetime =
                crate::game::unit_types::unit_missile_lifetime(self.unit_type).unwrap_or(102.);
            // Old JSON has only the countdown, possibly unset at spawn.
            let age = if self.missile_time > 0. {
                (lifetime - self.missile_time).clamp(0., lifetime)
            } else {
                0.
            };
            MissileClock::new(lifetime, age)
        })
    }

    pub(crate) fn valid_missile_clock(&self) -> bool {
        self.missile_clock.is_none_or(|clock| {
            self.entity_class == 39
                && crate::game::unit_types::unit_missile_lifetime(self.unit_type).is_some()
                && clock.lifetime.is_finite()
                && clock.scan_time.is_none_or(f32::is_finite)
                && (0.0..=clock.lifetime).contains(&clock.age)
                && clock.remaining() == self.missile_time
        })
    }
}
