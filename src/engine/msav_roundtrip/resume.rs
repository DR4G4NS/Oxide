//! Native save metadata. Map hosting starts a new round, while loading a
//! saved game must keep its active clock, resources and objective counters.
use crate::{
    engine::world_stream::NetworkMetadata,
    game::block_names::{block_id_from_name, block_name_from_id},
    logic::{item_name_from_id, try_item_id_from_name},
    network::{
        units::rules::{arc_json_to_strict, WaveRules},
        world::DynamicWorld,
    },
    state::game_state::{GameMode, GameStats},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::{Error, ErrorKind, Result},
    sync::atomic::Ordering,
};

type Counts = BTreeMap<String, u32>;

#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct NativeStats {
    enemy_units_destroyed: u32,
    waves_lasted: u32,
    buildings_built: u32,
    buildings_deconstructed: u32,
    buildings_destroyed: u32,
    units_created: u32,
    placed_block_count: Counts,
    destroyed_block_count: Counts,
    core_item_count: Counts,
}

fn tally(values: &[(i16, u32)], name: fn(i16) -> Option<&'static str>) -> Counts {
    let mut counts = Counts::new();
    for &(id, n) in values {
        if let Some(key) = name(id) {
            let current = counts.entry(key.to_owned()).or_default();
            *current = current.saturating_add(n).min(i32::MAX as u32);
        }
    }
    counts
}

pub(super) fn write_stats(stats: &GameStats) -> Result<String> {
    let data = NativeStats {
        enemy_units_destroyed: stats.enemy_units_destroyed,
        waves_lasted: stats.waves_lasted,
        buildings_built: stats.buildings_built,
        buildings_deconstructed: stats.buildings_deconstructed,
        buildings_destroyed: stats.buildings_destroyed,
        units_created: stats.units_created,
        placed_block_count: tally(&stats.placed_block_count, block_name_from_id),
        destroyed_block_count: tally(&stats.destroyed_block_count, block_name_from_id),
        core_item_count: tally(&stats.core_item_count, item_name_from_id),
    };
    Ok(serde_json::to_string(&data)?)
}

fn read_counts(values: Counts, id: fn(&str) -> Option<i16>) -> Vec<(i16, u32)> {
    let mut rows = values
        .into_iter()
        .filter_map(|(k, n)| Some((id(&k)?, n)))
        .collect::<Vec<_>>();
    rows.sort_unstable_by_key(|r| r.0);
    rows
}

fn read_stats(raw: &str) -> Result<GameStats> {
    let stats: NativeStats = serde_json::from_str(&arc_json_to_strict(raw)).map_err(|e| {
        Error::new(
            ErrorKind::InvalidData,
            format!("invalid MSAV statistics: {e}"),
        )
    })?;
    Ok(GameStats {
        enemy_units_destroyed: stats.enemy_units_destroyed,
        waves_lasted: stats.waves_lasted,
        buildings_built: stats.buildings_built,
        buildings_deconstructed: stats.buildings_deconstructed,
        buildings_destroyed: stats.buildings_destroyed,
        units_created: stats.units_created,
        placed_block_count: read_counts(stats.placed_block_count, block_id_from_name),
        destroyed_block_count: read_counts(stats.destroyed_block_count, block_id_from_name),
        core_item_count: read_counts(stats.core_item_count, try_item_id_from_name),
    })
}

pub(crate) struct Round {
    wave: u32,
    countdown: f32,
    tick: f32,
    stats: GameStats,
    pub(crate) mode: GameMode,
}

impl Round {
    pub(crate) fn read(meta: &NetworkMetadata, rules: &WaveRules) -> Result<Self> {
        let get = |field: &str| {
            meta.tags
                .iter()
                .rev()
                .find_map(|(k, v)| (k == field).then_some(v.as_str()))
        };
        let number = |field: &str, fallback: f32| -> Result<f32> {
            match get(field) {
                None => Ok(fallback),
                Some(s) => crate::engine::arc_number::parse(s)
                    .map(|n| n as f32)
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| {
                        Error::new(ErrorKind::InvalidData, format!("invalid MSAV {field}"))
                    }),
            }
        };
        let wave = get("wave")
            .unwrap_or("0")
            .parse::<u32>()
            .ok()
            .filter(|&v| v <= i32::MAX as u32)
            .ok_or_else(|| Error::new(ErrorKind::InvalidData, "invalid MSAV wave"))?;
        let mode = if rules.pvp {
            GameMode::Pvp
        } else if rules.editor {
            GameMode::Editor
        } else if rules.attack_mode {
            GameMode::Attack
        } else if rules.infinite_resources {
            GameMode::Sandbox
        } else {
            GameMode::Survival
        };
        Ok(Self {
            wave,
            countdown: number("wavetime", rules.wave_spacing)?,
            tick: number("tick", 0.)?,
            stats: read_stats(get("stats").unwrap_or("{}"))?,
            mode,
        })
    }
    pub(crate) fn apply(self, world: &DynamicWorld) {
        let state = &world.game_state;
        *state.mode.write() = self.mode;
        *state.game_stats.write() = self.stats;
        state.wave.store(self.wave, Ordering::Relaxed);
        *state.wave_time.write() = self.countdown;
        *state.simulation_time.write() = self.tick;
        state.enemies_count.store(
            crate::network::combat::enemy::hostile_unit_count(world),
            Ordering::Relaxed,
        );
        crate::network::core_inventory::restore_saved_modules(world);
    }
}

#[cfg(test)]
mod tests;
