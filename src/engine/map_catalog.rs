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

#[derive(Default)]
pub(crate) struct MapCatalog(BTreeMap<String, MapFilter>);

impl MapCatalog {
    pub(crate) fn installed() -> Self {
        Self::read(&[
            (MapFilter::Custom, Path::new("maps")),
            (MapFilter::Default, Path::new("third_party/mindustry-maps")),
            (MapFilter::Default, Path::new("../core/assets/maps/default")),
        ])
    }

    fn read(directories: &[(MapFilter, &Path)]) -> Self {
        let mut maps = BTreeMap::from([("maze".to_owned(), MapFilter::Default)]);
        for &(kind, directory) in directories {
            let Ok(entries) = std::fs::read_dir(directory) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let Some(name) = path.file_stem().and_then(|name| name.to_str()) else {
                    continue;
                };
                // resolve_host_map checks the embedded maze first, then the
                // custom folder before default maps with the same name.
                if path.extension().is_none_or(|ext| ext != "msav")
                    || name.chars().any(char::is_control)
                    || maps.contains_key(name)
                    || !path.is_file()
                {
                    continue;
                }
                if std::fs::File::open(path.as_path())
                    .and_then(super::SaveIO::read_meta)
                    .is_ok()
                {
                    maps.insert(name.to_owned(), kind);
                }
            }
        }
        Self(maps)
    }

    pub(crate) fn names(&self, filter: MapFilter) -> Vec<String> {
        self.0
            .iter()
            .filter(|(_, kind)| filter == MapFilter::All || **kind == filter)
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// Maps.ShuffleMode first selects a pool, then excludes the previous
    /// map (unless alone) and checks mode suitability. Uniform sampling
    /// gives the same distribution as taking the first match after shuffle.
    pub(crate) fn shuffled(
        mut self,
        pool: MapFilter,
        rotation: &[String],
        mode: GameMode,
        previous: &str,
    ) -> Option<String> {
        if !rotation.is_empty() {
            let selected: std::collections::HashSet<_> = rotation.iter().collect();
            self.0.retain(|name, _| selected.contains(name));
        }
        let pool = if pool == MapFilter::Custom && !self.0.values().any(|&k| k == MapFilter::Custom)
        {
            MapFilter::Default
        } else {
            pool
        };
        self.0.retain(|_, k| pool == MapFilter::All || *k == pool);
        let alone = self.0.len() == 1;
        self.0
            .into_iter()
            .filter(|(name, kind)| {
                if !alone && name == previous {
                    return false;
                }
                let custom = *kind == MapFilter::Custom;
                let pvp = !custom && matches!(name.as_str(), "veins" | "glacier" | "passage");
                match mode {
                    GameMode::Pvp => custom || pvp,
                    GameMode::Editor => true,
                    _ => !pvp,
                }
            })
            .map(|(name, _)| name)
            .choose(&mut rand::thread_rng())
    }
}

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
