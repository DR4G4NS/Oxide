//! The console and the two round-change paths share the same readable maps.
use crate::state::game_state::GameMode;
use rand::seq::IteratorRandom;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapFilter {
    Custom,
    Default,
    All,
}

// Both supported builds ship Canyon but omit it from Maps.load.
pub(super) const BUILTIN: &[&str] = &[
    "maze",
    "fortress",
    "labyrinth",
    "islands",
    "tendrils",
    "caldera",
    "wasteland",
    "shattered",
    "fork",
    "triad",
    "mudFlats",
    "moltenLake",
    "archipelago",
    "debrisField",
    "domain",
    "veins",
    "glacier",
    "passage",
];

use super::campaign_maps::CampaignArchive;

#[derive(Clone)]
enum Source {
    Embedded,
    File(std::path::PathBuf),
    Archive(CampaignArchive),
}

#[derive(Clone)]
struct Entry {
    kind: MapFilter,
    title: String,
    source: Source,
}

#[derive(Clone, Default)]
pub(crate) struct MapCatalog(BTreeMap<String, Entry>);

fn search_key(text: &str) -> String {
    let plain = crate::state::administration::display::strip_colors(text);
    super::arc_text::case_key(&plain.replace('_', " "))
}

impl MapCatalog {
    pub(crate) fn installed(archive: Option<&CampaignArchive>) -> Self {
        Self::from_paths(archive, Path::new("maps"))
    }

    fn from_paths(archive: Option<&CampaignArchive>, custom: &Path) -> Self {
        let Some(jar) = archive.filter(|jar| !jar.defaults.is_empty()) else {
            return Self::read(&[
                (MapFilter::Custom, custom),
                (MapFilter::Default, Path::new("third_party/mindustry-maps")),
                (MapFilter::Default, Path::new("../core/assets/maps/default")),
            ]);
        };
        // Unregistered campaign maps remain available by their old names
        // and explicit paths, but do not enter the vanilla shuffle pool.
        let mut catalog = Self::read(&[(MapFilter::Custom, custom)]);
        for (key, title) in jar.defaults.iter() {
            if catalog
                .0
                .get(key)
                .is_some_and(|m| m.kind == MapFilter::Custom)
            {
                continue;
            }
            catalog.0.insert(
                key.clone(),
                Entry {
                    kind: MapFilter::Default,
                    title: title.clone(),
                    source: Source::Archive(jar.clone()),
                },
            );
        }
        catalog
    }

    fn read(directories: &[(MapFilter, &Path)]) -> Self {
        let mut maps = Self::default();
        maps.0.insert(
            "maze".to_owned(),
            Entry {
                kind: MapFilter::Default,
                title: "Maze".to_owned(),
                source: Source::Embedded,
            },
        );
        for &(kind, directory) in directories {
            maps.scan(kind, directory);
        }
        maps
    }

    fn scan(&mut self, kind: MapFilter, root: &Path) {
        let mut pending = vec![root.to_owned()];
        while let Some(directory) = pending.pop() {
            let Ok(entries) = std::fs::read_dir(directory) else {
                continue;
            };
            let mut entries: Vec<_> = entries.flatten().collect();
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                let path = entry.path();
                if kind == MapFilter::Custom && entry.file_type().is_ok_and(|t| t.is_dir()) {
                    pending.push(path);
                    continue;
                }
                if path
                    .extension()
                    .is_none_or(|ext| !ext.eq_ignore_ascii_case("msav"))
                    || !path.is_file()
                {
                    continue;
                }
                let relative = path.strip_prefix(root).unwrap_or(&path).with_extension("");
                let Some(name) = relative.to_str() else {
                    continue;
                };
                if name.chars().any(char::is_control) || self.0.contains_key(name) {
                    continue;
                }
                if let Ok(title) = std::fs::File::open(&path).and_then(super::SaveIO::map_title) {
                    self.0.insert(
                        name.to_owned(),
                        Entry {
                            kind,
                            title,
                            source: Source::File(path),
                        },
                    );
                }
            }
        }
    }

    /// SaveVersion looks up the original map by exact editor title.
    pub(crate) fn by_title(&self, title: &str) -> Option<String> {
        self.0
            .iter()
            .filter(|(_, entry)| entry.title == title)
            .min_by_key(|(_, entry)| entry.kind != MapFilter::Custom)
            .map(|(name, _)| name.clone())
    }

    /// Keep the filename as the stable key in admin rotations and saves.
    pub(crate) fn lookup(&self, query: &str) -> Option<String> {
        if self.0.contains_key(query) {
            return Some(query.to_owned());
        }
        let plain = search_key(query);
        if plain.is_empty() {
            return None;
        }
        self.0
            .iter()
            .filter(|(_, entry)| search_key(&entry.title) == plain)
            .min_by_key(|(_, entry)| entry.kind != MapFilter::Custom)
            .map(|(name, _)| name)
            .or_else(|| self.0.keys().find(|name| search_key(name) == plain))
            .cloned()
    }

    pub(crate) fn load(&self, key: &str) -> std::io::Result<Option<Vec<u8>>> {
        match self.0.get(key).map(|entry| &entry.source) {
            Some(Source::Embedded) => Ok(None),
            Some(Source::File(path)) => std::fs::read(path).map(Some),
            Some(Source::Archive(jar)) => jar.builtin(key).map(Some),
            None => Err(std::io::ErrorKind::NotFound.into()),
        }
    }

    pub(crate) fn names(&self, filter: MapFilter) -> Vec<String> {
        self.0
            .iter()
            .filter(|(_, entry)| filter == MapFilter::All || entry.kind == filter)
            .map(|(name, _)| name.clone())
            .collect()
    }

    pub(crate) fn shuffled(
        self,
        pool: MapFilter,
        rotation: &[String],
        mode: GameMode,
        previous: &str,
    ) -> Option<String> {
        self.eligible(pool, rotation, mode, previous)
            .choose(&mut rand::thread_rng())
    }

    /// Maps.ShuffleMode first selects a pool, then excludes the previous
    /// map (unless alone) and checks mode suitability. Uniform sampling
    /// gives the same distribution as taking the first match after shuffle.
    fn eligible<'a>(
        mut self,
        pool: MapFilter,
        rotation: &[String],
        mode: GameMode,
        previous: &'a str,
    ) -> impl Iterator<Item = String> + 'a {
        if !rotation.is_empty() {
            let selected: std::collections::HashSet<_> = rotation.iter().collect();
            self.0.retain(|name, _| selected.contains(name));
        }
        let pool = if pool == MapFilter::Custom
            && !self.0.values().any(|entry| entry.kind == MapFilter::Custom)
        {
            MapFilter::Default
        } else {
            pool
        };
        self.0
            .retain(|_, k| pool == MapFilter::All || k.kind == pool);
        let alone = self.0.len() == 1;
        self.0
            .into_iter()
            .filter(move |(name, entry)| {
                if !alone && name == previous {
                    return false;
                }
                let custom = entry.kind == MapFilter::Custom;
                let pvp = !custom && matches!(name.as_str(), "veins" | "glacier" | "passage");
                match mode {
                    GameMode::Pvp => custom || pvp,
                    GameMode::Editor => true,
                    _ => !pvp,
                }
            })
            .map(|(name, _)| name)
    }
}

#[cfg(test)]
mod rotation;

#[cfg(test)]
mod tests {
    use super::{GameMode::*, MapCatalog, MapFilter::*};
    use std::fs;

    #[test]
    fn map_pools_follow_readability_precedence_and_gamemode() {
        let root = std::env::temp_dir().join(format!("oxide-pools-{}", std::process::id()));
        let builtin = root.join("builtin");
        let custom = root.join("custom");
        fs::create_dir_all(&builtin).unwrap();
        fs::create_dir_all(&custom).unwrap();
        let save = include_bytes!("../../third_party/mindustry-maps/frontier.msav");
        for path in [
            builtin.join("veins.msav"),
            builtin.join("first.msav"),
            custom.join("first.msav"),
            custom.join("maze.msav"),
            #[cfg(unix)]
            custom.join("invalid\nname.msav"),
            custom.join("ignored.zip"),
        ] {
            fs::write(path, save).unwrap();
        }
        fs::write(custom.join("broken.msav"), b"truncated").unwrap();
        let catalog = || MapCatalog::read(&[(Custom, &custom), (Default, &builtin)]);
        assert_eq!(catalog().names(All), ["first", "maze", "veins"]);
        assert_eq!(catalog().names(Default), ["maze", "veins"]);
        assert_eq!(catalog().names(Custom), ["first"]);
        assert_eq!(
            catalog().shuffled(Default, &[], Pvp, "maze").as_deref(),
            Some("veins")
        );
        assert_eq!(catalog().shuffled(Default, &[], Attack, "maze"), None);
        assert_eq!(
            catalog().shuffled(All, &[], Survival, "maze").as_deref(),
            Some("first")
        );
        assert_eq!(
            catalog().shuffled(Custom, &[], Pvp, "first").as_deref(),
            Some("first")
        );
        assert_eq!(
            catalog()
                .shuffled(Custom, &["maze".into()], Sandbox, "maze")
                .as_deref(),
            Some("maze")
        );
        assert_eq!(
            catalog().shuffled(Default, &[], Editor, "maze").as_deref(),
            Some("veins")
        );
        fs::remove_dir_all(root).unwrap();
    }
}
