//! Vanilla campaign content shared by map rules, objectives and saves.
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
    pub(crate) attack_after_waves: bool,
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
                    attack_after_waves: row[4].parse().unwrap(),
                },
            )
        })
        .collect()
});

pub(crate) fn preset(id: &str) -> Option<&'static Preset> {
    PRESETS.get(id)
}
