//! Campaign options belong to a planet. The currently played map has its
//! own live Rules (including temporary processor and operator overrides).
use super::{invalid, Campaign};
use serde::{Deserialize, Serialize};
use std::io::Result;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Difficulty {
    Casual,
    Easy,
    #[default]
    Normal,
    Hard,
    Eradication,
}

impl Difficulty {
    // Enemy health, spawn count and seconds between waves.
    pub fn multipliers(self) -> (f32, f32, f32) {
        match self {
            Self::Casual => (0.5, 0.5, 2.),
            Self::Easy => (1., 0.75, 1.5),
            Self::Normal => (1., 1., 1.),
            Self::Hard => (1.25, 1.5, 0.8),
            Self::Eradication => (1.5, 2., 0.6),
        }
    }

    pub fn count(self, amount: u32, boss: bool) -> u32 {
        if amount == 0 {
            return 0;
        }
        let adjusted = amount as f32 * self.multipliers().1;
        let count = if boss { adjusted } else { adjusted.round() };
        (count as u32).max(1)
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub(crate) struct Settings {
    pub difficulty: Difficulty,
    pub fog: bool,
    pub hide_spawns: bool,
    pub random_wave_ai: bool,
    pub pause_disabled: bool,
    pub rts_ai: bool,
    pub clear_on_loss: bool,
    pub invasions: bool,
}

impl Settings {
    pub fn defaults(planet: &str) -> Self {
        Self {
            fog: planet == "erekir",
            rts_ai: planet == "erekir",
            ..Default::default()
        }
    }

    pub fn update(&mut self, planet: &str, key: &str, value: &str) -> Result<()> {
        let boolean = || {
            value
                .parse::<bool>()
                .map_err(|_| invalid("expected true or false"))
        };
        match key {
            "difficulty" => {
                self.difficulty = serde_json::from_value(serde_json::Value::String(
                    value.to_owned(),
                ))
                .map_err(|_| invalid("expected casual, easy, normal, hard or eradication"))?
            }
            "fog" => self.fog = boolean()?,
            "hideSpawns" => self.hide_spawns = boolean()?,
            "randomWaveAI" => self.random_wave_ai = boolean()?,
            "pauseDisabled" => self.pause_disabled = boolean()?,
            "rtsAI" if planet == "serpulo" => self.rts_ai = boolean()?,
            "clearSectorOnLose" if planet == "serpulo" => self.clear_on_loss = boolean()?,
            "sectorInvasion" if planet == "serpulo" => self.invasions = boolean()?,
            _ => return Err(invalid("unsupported campaign rule on this planet")),
        }
        Ok(())
    }
}

impl Campaign {
    pub fn settings_for(&self, planet: &str) -> Settings {
        self.settings
            .get(planet)
            .copied()
            .unwrap_or_else(|| Settings::defaults(planet))
    }

    pub fn difficulty(&self) -> Difficulty {
        self.active
            .as_deref()
            .and_then(|key| key.split_once('-'))
            .map_or(Difficulty::Normal, |(planet, _)| {
                self.settings_for(planet).difficulty
            })
    }
}
