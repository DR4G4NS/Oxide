//! Persistent host progress. The published map owns the live item module.
//! While another sector is active, that base's balance lives here instead.
use crate::game::campaign::{self, playable, tree};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Error, ErrorKind, Result};
mod research;
mod routes;
pub(crate) mod settings;
pub(crate) mod shipping;
mod statistics;
mod stock;
pub(crate) use statistics::PlanetStats;
#[cfg(test)]
mod tests;

pub(crate) const ITEMS: usize = 22;
pub(crate) type Stock = [i32; ITEMS];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(crate) struct Origin {
    pub core: i32,
    pub preset: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Base {
    /// Immutable local MSAV generation, relative to the save directory.
    /// Never interpret checkpoint strings as file paths.
    pub archive: Option<u64>,
    pub origin: Option<Origin>,
    pub launched_from: Option<String>,
    pub attempts: u32,
    pub has_core: bool,
    /// Largest living core footprint at the last visit (zero on legacy checkpoints).
    pub core_size: u8,
    pub was_captured: bool,
    pub captures: u32,
    pub losses: u32,
    pub wave: u32,
    pub win_wave: i32,
    pub has_spawns: bool,
    pub minutes_captured: u32,
    pub invaded: bool,
    pub waves: bool,
    pub attack: bool,
    pub capacity: i32,
    pub items: Stock,
    // Keep the existing bounded item vector valid for older readers.
    #[serde(skip_serializing_if = "stock::empty")]
    pub overflow: Stock,
    pub destination: Option<String>,
    pub freight: shipping::Freight,
}

impl Base {
    pub fn captured(&self) -> bool {
        self.has_core && !self.waves && !self.attack
    }

    pub fn capture(&mut self) {
        if self.waves || self.attack || !self.was_captured {
            self.captures = self.captures.saturating_add(1);
        }
        self.was_captured = true;
        self.invaded = false;
        self.waves = false;
        self.attack = false;
    }

    pub fn lose(&mut self) {
        if self.has_core {
            self.losses = self.losses.saturating_add(1);
        }
        self.has_core = false;
        self.invaded = false;
        self.minutes_captured = 0;
        self.core_size = 0;
        self.items.fill(0);
        self.overflow.fill(0);
        self.capacity = 0;
        self.freight = shipping::Freight::default();
    }

    pub fn available(&self, active: bool) -> bool {
        self.has_core && (active || self.captured())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Campaign {
    /// Only an explicit campaign launch selects an automatic restart map.
    pub active: Option<String>,
    pub legacy_pads: bool,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, settings::Settings>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub statistics: BTreeMap<String, PlanetStats>,
    pub turn_time: f32,
    /// Arc time used by each sector's statistics interval. It advances
    /// across map changes, independently of the per-planet day cycle.
    pub freight_time: f64,
    /// Universe time is shared across the player's planets. It is
    /// independent of the current world's tick and pauses outside sectors.
    pub seconds: i32,
    pub fraction: f32,
    pub bases: BTreeMap<String, Base>,
    pub unlocked: BTreeSet<String>,
    pub paid: BTreeMap<String, Stock>,
    /// Status effects have unlock events but no technology nodes. They
    /// never go into the join-time Rules.researched list.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub effects: BTreeSet<i16>,
    /// Content type and ID in the order observed this update.
    #[serde(skip)]
    pub notify: Vec<(u8, i16)>,
}

fn invalid(reason: &str) -> Error {
    Error::new(ErrorKind::InvalidData, reason.to_owned())
}

impl Campaign {
    pub fn advance_clock(&mut self, dt: f32) -> (f32, f32) {
        let before = self.seconds as f32 + self.fraction;
        self.fraction += dt / 60.;
        if self.fraction >= 1. {
            self.seconds = self.seconds.saturating_add(self.fraction as i32);
            self.fraction %= 1.;
        }
        (before, self.seconds as f32 + self.fraction)
    }

    pub fn empty(&self) -> bool {
        self.active.is_none()
            && self.seconds == 0
            && self.fraction == 0.
            && self.settings.is_empty()
            && self.statistics.is_empty()
            && self.bases.is_empty()
            && self.unlocked.is_empty()
            && self.effects.is_empty()
            && self.paid.is_empty()
    }

    pub fn validate(&self) -> Result<()> {
        if self
            .active
            .as_ref()
            .is_some_and(|id| self.bases.get(id).and_then(|s| s.archive).is_none())
        {
            return Err(invalid("campaign has no archive for the active sector"));
        }
        for (planet, record) in &self.statistics {
            if !matches!(planet.as_str(), "serpulo" | "erekir") || !record.valid() {
                return Err(invalid("invalid campaign statistics"));
            }
        }
        for (planet, options) in &self.settings {
            if !matches!(planet.as_str(), "serpulo" | "erekir")
                || (planet == "erekir" && (options.clear_on_loss || options.invasions))
            {
                return Err(invalid("invalid campaign planet settings"));
            }
        }
        if self.seconds < 0 || !(0. ..1.).contains(&self.fraction) {
            return Err(invalid("invalid campaign clock"));
        }
        if !(0. ..=f64::from(f32::MAX)).contains(&self.freight_time) {
            return Err(invalid("invalid freight clock"));
        }
        if !(0. ..shipping::TURN).contains(&self.turn_time) {
            return Err(invalid("invalid campaign turn time"));
        }
        for (key, base) in &self.bases {
            base.freight.validate()?;
            let (planet, _) =
                playable(key).ok_or_else(|| invalid("unknown sector in campaign progress"))?;
            if base.core_size > 6 {
                return Err(invalid("invalid launch core size"));
            }
            if !base.valid_stock() {
                return Err(invalid("invalid sector inventory"));
            }
            for target in base.destination.iter().chain(&base.launched_from) {
                if target == key || playable(target).is_none_or(|(p, _)| p != planet) {
                    return Err(invalid("invalid sector export destination"));
                }
            }
        }
        if self
            .effects
            .iter()
            .any(|id| !(1..=crate::game::status::STATUS_DYNAMIC).contains(id))
        {
            return Err(invalid("unknown campaign status"));
        }
        for name in &self.unlocked {
            use crate::game::resources::{liquid_id_from_name, try_item_id_from_name};
            if tree::content(name).is_none()
                && try_item_id_from_name(name).is_none()
                && liquid_id_from_name(name).is_none()
            {
                return Err(invalid("unknown campaign unlock"));
            }
        }
        for (key, paid) in &self.paid {
            let node = key
                .split_once('/')
                .and_then(|(planet, name)| tree::find(planet, name))
                .ok_or_else(|| invalid("unknown research project"))?;
            for (item, n) in paid.iter().enumerate() {
                let needed = node
                    .required
                    .iter()
                    .find(|(id, _)| *id == item)
                    .map_or(0, |(_, n)| *n);
                if *n < 0 || *n > needed {
                    return Err(invalid("invalid partial research payment"));
                }
            }
        }
        Ok(())
    }

    pub fn can_enter(&self, id: &str) -> Result<()> {
        let (planet, _) =
            playable(id).ok_or_else(|| invalid("expected a Serpulo or Erekir sector"))?;
        if campaign::preset(id).is_some_and(|p| {
            p.shields
                .iter()
                .any(|required| !self.bases.get(*required).is_some_and(|b| b.captured()))
        }) && !self.bases.get(id).is_some_and(|b| b.captured())
        {
            return Err(invalid("sector is shielded by uncaptured bases"));
        }
        if self
            .bases
            .get(id)
            .is_some_and(|b| b.has_core || b.was_captured || b.losses > 0)
        {
            return Ok(());
        }
        if let Some(preset) = campaign::preset(id) {
            if preset.require_unlock
                && tree::find(planet, preset.name).is_some()
                && !self.has(preset.name)
            {
                return Err(invalid(&format!("sector {} is locked", preset.name)));
            }
        }
        Ok(())
    }

    pub fn set_destination(&mut self, from: &str, to: &str) -> Result<()> {
        let origin = playable(from).ok_or_else(|| invalid("invalid launch sector"))?;
        if from == to
            || playable(to).is_none_or(|d| d.0 != origin.0)
            || !self.bases.get(to).is_some_and(|s| s.has_core)
        {
            return Err(invalid("choose a different base on the same planet"));
        }
        let base = self
            .bases
            .get_mut(from)
            .filter(|s| s.has_core)
            .ok_or_else(|| invalid("launch sector has no core"))?;
        let affects_active = self.active.as_deref() == Some(to)
            || base
                .destination
                .as_ref()
                .is_some_and(|old| self.active.as_ref() == Some(old));
        base.destination = Some(to.into());
        if affects_active {
            self.refresh_imports();
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchSelection {
    pub core: Option<String>,
    pub items: Vec<(String, i32)>,
    pub schematic: Option<String>,
}

/// Administrative requests arrive exclusively through the local console.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CampaignCommand {
    Status,
    Play {
        sector: String,
        map: Option<String>,
    },
    Launch {
        sector: String,
        selection: LaunchSelection,
    },
    Rule {
        key: String,
        value: String,
    },
    Research(String),
    Export(String),
    Pads {
        legacy: bool,
    },
}
