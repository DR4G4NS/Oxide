//! A world processor can change the mission at runtime. Headless builds
//! resolve Iconc names without loading client fonts or translation bundles.
use super::WorldView;
use std::{
    collections::HashMap,
    sync::{atomic::Ordering, LazyLock},
};

static ICONS: LazyLock<HashMap<&str, char>> = LazyLock::new(|| {
    include_str!("../game/logic_icons.tsv")
        .lines()
        .skip(1)
        .map(|row| {
            let (name, code) = row.split_once('\t').unwrap();
            (name, char::from_u32(code.parse().unwrap()).unwrap())
        })
        .collect()
});

fn format_icons(input: &str) -> String {
    if !input.contains(':') {
        return input.to_owned();
    }
    let mut tokens = input.trim_end_matches(':').split(':');
    let mut result = tokens.next().unwrap_or_default().to_owned();
    let mut found = false;
    while let Some(name) = tokens.next() {
        if let Some(icon) = ICONS.get(name) {
            found = true;
            result.push(*icon);
            // The closing delimiter belongs to this substitution.
            result.push_str(tokens.next().unwrap_or_default());
        } else {
            result.push(':');
            result.push_str(name);
        }
    }
    if found {
        result
    } else {
        input.to_owned()
    }
}

impl WorldView<'_> {
    pub(crate) fn set_mission(&self, text: &str) {
        let mission = format_icons(text);
        let mut rules = self.world.wave_rules.write();
        if rules.details.mission.as_ref() != Some(&mission) {
            rules.details.mission = Some(mission);
            self.world.persistence_dirty.store(true, Ordering::Relaxed);
        }
    }
}
