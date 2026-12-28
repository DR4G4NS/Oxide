//! Vanilla campaign content shared by map rules, objectives and saves.
pub(crate) mod damage;
pub(crate) mod grid;
pub(crate) mod sunlight;
pub(crate) mod tree;
use std::{collections::HashMap, sync::LazyLock};

fn table<T: std::str::FromStr>(data: &'static str) -> HashMap<&'static str, T> {
    data.lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let (name, value) = line.split_once('\t').unwrap();
            (name, value.parse().ok().expect("invalid content table"))
        })
        .collect()
}

static PLANETS: LazyLock<HashMap<&str, u16>> = LazyLock::new(|| table(include_str!("planets.tsv")));
static UNLOCKS: LazyLock<HashMap<&str, bool>> =
    LazyLock::new(|| table(include_str!("unlocks.tsv")));

pub(crate) fn initially_unlocked(name: &str) -> Option<bool> {
    UNLOCKS.get(name).copied()
}

pub(crate) fn default_environment(planet: &str) -> i32 {
    if planet == "erekir" {
        17
    } else {
        super::unit_types::RULES_ENV_DEFAULT
    }
}

pub(crate) fn known_planet(name: &str) -> bool {
    PLANETS.contains_key(name)
}

/// Sector IDs index a planet's grid. They are independent of the smaller
/// SectorPreset list and the content ID of a named map.
pub(crate) fn sector(value: &str) -> Option<(&str, u16)> {
    let (name, index) = value.rsplit_once('-')?;
    let index = index.parse::<u16>().ok()?;
    (index < *PLANETS.get(name)?).then_some((name, index))
}

/// Active SectorPreset mappings, after the planet data supplied by the
/// selected build has remapped legacy grid positions.
pub(crate) struct Preset {
    pub(crate) sector: &'static str,
    pub(crate) name: &'static str,
    pub(crate) capture_wave: i32,
    pub(crate) add_starting_items: bool,
    pub(crate) require_unlock: bool,
    pub(crate) attack_after_waves: bool,
    pub(crate) loadout: bool,
    pub(crate) designs: bool,
    pub(crate) shields: Vec<&'static str>,
}

impl Preset {
    pub(crate) fn map_path(&self) -> String {
        let (planet, index) = playable(self.sector).unwrap();
        if self.name.starts_with("sector-serpulo-") {
            format!("{planet}/hidden/{index}")
        } else {
            format!("{planet}/{}", self.name)
        }
    }
}

static PRESETS: LazyLock<HashMap<&str, Preset>> = LazyLock::new(|| {
    include_str!("sectors.tsv")
        .lines()
        .skip(1)
        .map(|line| {
            let row: Vec<_> = line.split('\t').collect();
            (
                row[0],
                Preset {
                    sector: row[0],
                    name: row[1],
                    capture_wave: row[3].parse().unwrap(),
                    add_starting_items: row[5].parse().unwrap(),
                    require_unlock: row[7].parse().unwrap(),
                    attack_after_waves: row[4].parse().unwrap(),
                    loadout: row[9].parse().unwrap(),
                    designs: row[10].parse().unwrap(),
                    shields: row[11].split(',').filter(|id| *id != "-").collect(),
                },
            )
        })
        .collect()
});

pub(crate) fn preset(id: &str) -> Option<&'static Preset> {
    PRESETS.get(id)
}

/// Only the two vanilla campaign grids are playable. Other valid planet
/// and sector IDs still round-trip as ordinary rules metadata.
pub(crate) fn playable(id: &str) -> Option<(&str, u16)> {
    let (planet, index) = sector(id)?;
    (matches!(planet, "serpulo" | "erekir") && id == format!("{planet}-{index}"))
        .then_some((planet, index))
}

pub(crate) fn resolve_sector(input: &str) -> Option<String> {
    if playable(input).is_some() {
        return Some(input.to_owned());
    }
    PRESETS
        .values()
        .find(|p| p.name.eq_ignore_ascii_case(input))
        .map(|p| p.sector.to_owned())
}
