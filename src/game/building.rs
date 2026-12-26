//! Optional parts of the common BuildingComp base, independent of the
//! subclass revision. A boost belongs to an instance and ends on replacement.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BuildingModifiers {
    pub time_scale: f32,
    pub remaining_ticks: f32,
    pub disabled_by: Option<i32>,
    pub visible_flags: u64,
}

impl Default for BuildingModifiers {
    fn default() -> Self {
        Self {
            time_scale: 1.0,
            remaining_ticks: 0.0,
            disabled_by: None,
            visible_flags: 0,
        }
    }
}

impl BuildingModifiers {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn valid(self) -> bool {
        self.time_scale.is_finite()
            && self.time_scale >= 0.
            && self.remaining_ticks.is_finite()
            && self.remaining_ticks >= 0.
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
