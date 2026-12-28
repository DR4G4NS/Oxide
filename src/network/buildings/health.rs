//! Building health is sampled when NetServer polls the positions. Do
//! not send a stale sample after a heal, destruction or replacement.
use super::{
    construction::project_at,
    snapshot::{dynamic_tile_health, is_core_block},
};
use crate::network::{
    combat::enemy::base_building_at,
    world::{core_position_for_team, core_team_at_position, team_core_snapshot, DynamicWorld},
};

/// The first Sharded core also has a legacy health field. A join,
/// repair, logic assignment and hit must agree on the next value.
pub(crate) fn assign_core(w: &DynamicWorld, team: u8, pos: i32, hp: f32) {
    set_core(w, team, pos, hp);
    w.strategy.health.mark_building(pos);
}

pub(crate) fn set_core(w: &DynamicWorld, team: u8, pos: i32, hp: f32) {
    if team == 1 && core_position_for_team(w, team) == pos {
        *w.game_state.core_health.write() = hp;
    }
    if let Some(mut cores) = w.team_core_lists.get_mut(&team) {
        if let Some(core) = cores.iter_mut().find(|c| c.position == pos) {
            core.health = hp;
        }
    }
    if let Some(mut core) = w.cores.get_mut(&team).filter(|c| c.position == pos) {
        core.health = hp;
    }
    if let Some(mut tile) = w
        .tiles
        .get_mut(&pos)
        .filter(|t| t.team == team && is_core_block(t.block))
    {
        tile.health = hp;
    }
    if let Some(mut base) = w
        .base_buildings
        .get_mut(&pos)
        .filter(|t| t.team == team && is_core_block(t.block))
    {
        base.health = hp;
    }
}

fn at_poll(w: &DynamicWorld, pos: i32) -> Option<f32> {
    let tile = project_at(w, pos, |t| {
        (t.position, t.block, t.team, dynamic_tile_health(t))
    });
    let (origin, team) = match tile {
        Some((_, 0, _, _)) => return None,
        Some((_, block, _, hp)) if !is_core_block(block) => return Some(hp),
        Some((origin, _, team, _)) => (origin, Some(team)),
        None => (pos, core_team_at_position(w, pos)),
    };
    if let Some(team) = team {
        let cores = team_core_snapshot(w, team);
        if team == 1 && cores.first().is_some_and(|c| c.position == origin) {
            return Some(*w.game_state.core_health.read());
        }
        if let Some(core) = cores.iter().find(|c| c.position == origin) {
            return Some(core.health);
        }
    }
    tile.map(|(_, _, _, hp)| hp)
        .or_else(|| base_building_at(w, pos).map(|building| building.health))
}

pub(crate) fn take_updates(w: &DynamicWorld) -> Vec<(i32, f32)> {
    w.strategy
        .health
        .take_positions()
        .into_iter()
        .filter_map(|pos| Some((pos, at_poll(w, pos)?)))
        .collect()
}
