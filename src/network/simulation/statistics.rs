//! Counters consumed by objectives and SaveVersion metadata. The default
//! team is a mutable rule. A placement also has a distinct builder and
//! an interrupted site counts as the actual ConstructBlock on the tile.
use crate::{
    network::world::DynamicWorld,
    state::{game_state::GameStats, strategy::BuilderRef},
};
use std::collections::BTreeMap;

fn bump(table: &mut BTreeMap<i16, u32>, id: i16) {
    let value = table.entry(id).or_default();
    *value = value.saturating_add(1);
}

fn owner(w: &DynamicWorld, actor: BuilderRef) -> Option<u8> {
    match actor {
        BuilderRef::Unit(id) => w
            .enemies
            .get(&id)
            .map(|u| u.team)
            .or_else(|| w.players.get(&id).map(|u| u.team)),
        BuilderRef::Building(pos) => w.tiles.get(&pos).map(|t| t.team),
        BuilderRef::None => None,
    }
}

pub(crate) fn build_end(w: &DynamicWorld, actor: BuilderRef, team: u8, block: i16, breaking: bool) {
    let default = w.wave_rules.read().default_team;
    let friendly = team == default || owner(w, actor) == Some(default);
    record_work(w, team == default, friendly, block, breaking);
}

// Contact damage runs inside the moving unit update. The caller already
// knows its team and must not reacquire the same unit's DashMap shard.
pub(crate) fn prop(w: &DynamicWorld, team: u8, actor_team: Option<u8>, block: i16) {
    let default = w.wave_rules.read().default_team;
    let friendly = team == default || actor_team == Some(default);
    record_work(w, team == default, friendly, block, true);
}

fn record_work(w: &DynamicWorld, ours: bool, friendly: bool, block: i16, breaking: bool) {
    if !friendly {
        return;
    }
    {
        let mut s = w.game_state.game_stats.write();
        if breaking {
            s.buildings_deconstructed = s.buildings_deconstructed.saturating_add(1);
        } else {
            s.buildings_built = s.buildings_built.saturating_add(1);
            // The objective checks the event team alone, even when a
            // member of the default team finished the work.
            if ours {
                GameStats::bump_block(&mut s.placed_block_count, block);
            }
        }
    }
    if let Some(p) = w.game_state.extras.campaign.lock().statistics_mut() {
        bump(
            if breaking {
                &mut p.buildings_deconstructed
            } else {
                &mut p.buildings_built
            },
            block,
        );
    }
}

pub(crate) fn destroyed(w: &DynamicWorld, team: u8, block: i16) {
    let ours = team == w.wave_rules.read().default_team;
    {
        let mut s = w.game_state.game_stats.write();
        if ours {
            s.buildings_destroyed = s.buildings_destroyed.saturating_add(1);
        } else {
            GameStats::bump_block(&mut s.destroyed_block_count, block);
        }
    }
    if let Some(p) = w.game_state.extras.campaign.lock().statistics_mut() {
        bump(
            if ours {
                &mut p.buildings_destroyed
            } else {
                &mut p.enemy_buildings_destroyed
            },
            block,
        );
    }
}

pub(crate) fn produced(w: &DynamicWorld, team: u8, kind: i16) {
    if team != w.wave_rules.read().default_team {
        return;
    }
    {
        let mut s = w.game_state.game_stats.write();
        s.units_created = s.units_created.saturating_add(1);
    }
    if let Some(p) = w.game_state.extras.campaign.lock().statistics_mut() {
        bump(&mut p.units_produced, kind);
    }
}

pub(crate) fn killed(w: &DynamicWorld, ours: bool, kind: i16) {
    if !ours {
        let mut s = w.game_state.game_stats.write();
        s.enemy_units_destroyed = s.enemy_units_destroyed.saturating_add(1);
    }
    if let Some(p) = w.game_state.extras.campaign.lock().statistics_mut() {
        bump(
            if ours {
                &mut p.units_destroyed
            } else {
                &mut p.enemy_units_destroyed
            },
            kind,
        );
    }
}
