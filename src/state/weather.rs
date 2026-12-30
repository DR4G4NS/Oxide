//! Class 14, the independent weather entities in Groups.sync.
use crate::{engine::arc_rand::ArcRand, game::weather};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct WeatherEntry {
    pub entity_id: i32,
    pub weather_id: i16,
    pub intensity: f32,
    #[serde(with = "lifetime")]
    pub remaining: f32,
    pub opacity: f32,
    pub effect_time: f32,
    pub wind: (f32, f32),
    pub position: (f32, f32),
}

impl WeatherEntry {
    pub(crate) fn valid(&self) -> bool {
        weather::get(self.weather_id).is_some()
            && (0..i32::MAX - 2).contains(&self.entity_id)
            && self.remaining >= 0.
            && (0. ..=1.).contains(&self.intensity)
            && (0. ..=1.).contains(&self.opacity)
            && [
                self.wind.0,
                self.wind.1,
                self.position.0,
                self.position.1,
                self.effect_time,
            ]
            .into_iter()
            .all(f32::is_finite)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(crate) struct WeatherState {
    pub entries: Vec<WeatherEntry>,
    /// Preserve the sequence across JSON saves. A fresh WeatherState in
    /// the native pool samples one initial direction before the Call's
    /// wind is assigned. Reusing a released state skips that draw.
    pub random: (u64, u64),
    /// Older JSON checkpoints had a private weather stream. Keep
    /// spending that stream for games already in progress.
    #[serde(default)]
    pub shared_random: bool,
    pub free: usize,
    pub queued: usize,
}

impl Default for WeatherState {
    fn default() -> Self {
        Self {
            entries: vec![],
            random: ArcRand::new(0).state(),
            shared_random: true,
            free: 0,
            queued: 0,
        }
    }
}

impl WeatherState {
    pub fn valid(&self) -> bool {
        let mut ids = std::collections::HashSet::new();
        self.random != (0, 0)
            && self.entries.len() <= weather::LIMIT
            && self.free <= weather::LIMIT
            && self.queued <= weather::LIMIT
            && self
                .entries
                .iter()
                .all(|entry| entry.valid() && ids.insert(entry.entity_id))
    }
    pub fn active(&self, id: i16) -> bool {
        self.entries.iter().any(|entry| entry.weather_id == id)
    }
    pub fn sample(&mut self, shared: &mut ArcRand) -> f32 {
        let mut legacy;
        let random = if self.shared_random {
            shared
        } else {
            legacy = ArcRand::from_state(self.random.0, self.random.1);
            &mut legacy
        };
        let value = random.next_float();
        self.random = random.state();
        value
    }
    pub fn direction(&mut self, random: &mut ArcRand) -> (f32, f32) {
        let angle = self.sample(random) * std::f32::consts::TAU;
        (crate::game::arc_cos(angle), crate::game::arc_sin(angle))
    }
}

// JSON does not have an infinite number. Permanent weather is the only
// non-finite value accepted in this field, including after a restart.
mod lifetime {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(f: &f32, s: S) -> Result<S::Ok, S::Error> {
        if *f == f32::INFINITY {
            s.serialize_str("Infinity")
        } else {
            s.serialize_f32(*f)
        }
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
        match serde_json::Value::deserialize(d)? {
            serde_json::Value::Number(n) => n
                .as_f64()
                .map(|f| f as f32)
                .filter(|x| x.is_finite())
                .ok_or_else(|| serde::de::Error::custom("invalid weather life")),
            serde_json::Value::String(s) if s == "Infinity" => Ok(f32::INFINITY),
            _ => Err(serde::de::Error::custom("invalid weather life")),
        }
    }
}
