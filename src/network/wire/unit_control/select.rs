//! BuildingControlSelect checks the selected building, then emits nested
//! player spawns before the selection packet. Possessing a turret directly
//! is the separate UnitControl RPC.
use super::*;
use crate::network::{codec::Writes, outbound::FrameEmit, units::respawn};

fn target(w: &DynamicWorld, pos: i32) -> Option<DynamicTile> {
    dynamic_at(w, pos)
        .or_else(|| {
            let b = base_building_at(w, pos)?;
            Some(DynamicTile {
                position: b.position,
                block: b.block,
                team: b.team,
                health: b.health,
                ..Default::default()
            })
        })
        .filter(|t| t.block != 0 && t.health > 0.)
}

fn has_pilot(w: &DynamicWorld, p: &SessionPlayer, team: u8) -> bool {
    if crate::network::economy::player_is_dead(w, p) {
        return false;
    }
    match p.controlled_unit {
        ControlledUnit::Core => true,
        ControlledUnit::Building(pos) => {
            resolve_controllable_building(w, pos, team).is_some()
                && controlling_player_for_building(w, pos) == Some(p.id)
        }
        ControlledUnit::Standard(id) => w.enemies.get(&id).is_some_and(|u| {
            u.team == team
                && u.health > 0.
                && u.authority == UnitAuthority::Player { player_id: p.id }
        }),
    }
}

/// Only the best core remains available when possession is disabled.
/// Missing references, dead players and this rule precede the action filter.
pub(crate) fn candidate(w: &DynamicWorld, p: &SessionPlayer, pos: i32) -> Option<DynamicTile> {
    let t = target(w, pos)?;
    let team = player_team(w, p);
    let possession = w.wave_rules.read().possession_allowed;
    if !has_pilot(w, p, team)
        || !possession && best_core_position_for_team(w, team, p.x, p.y) != Some(t.position)
    {
        return None;
    }
    Some(t)
}

pub(crate) fn apply(
    w: &DynamicWorld,
    p: &mut SessionPlayer,
    t: &DynamicTile,
    out: &dyn FrameEmit,
) -> std::io::Result<bool> {
    let team = player_team(w, p);
    if t.team != team || !has_pilot(w, p, team) {
        return Ok(false);
    }
    let before = p.controlled_unit;
    let selected = encode_unit_building_control_select_frame(p, before, t.position)?;
    if !is_core_block(t.block) {
        if crate::network::economy::embark(w, p, t) {
            out.broadcast(selected);
            w.persistence_dirty.store(true, Ordering::Relaxed);
            return Ok(true);
        }
        return Ok(false);
    }
    let Some(state) = w
        .players
        .get(&p.unit_id)
        .filter(|s| s.player_id == p.id && s.team == team && !s.dead)
        .map(|s| s.clone())
    else {
        return Ok(false);
    };
    if target(w, t.position).is_none_or(|live| {
        live.identity() != t.identity() || live.team != team || live.block != t.block
    }) {
        return Ok(false);
    }
    let core = TeamCore {
        position: t.position,
        block: t.block,
        health: t.health,
        max_health: crate::game::content::block_health(t.block),
    };
    let retire = (before == ControlledUnit::Core)
        .then(|| encode_unit_despawn_frame(p, before))
        .transpose()?;
    if respawn::request_at(w, p, state, Some(core)).is_some() {
        let mut spawn = Vec::with_capacity(8);
        spawn.write_i(t.position)?;
        spawn.write_i(p.id)?;
        out.broadcast(frame_generated_packet(
            PLAYER_SPAWN_PACKET_ID,
            &spawn,
            false,
        )?);
    }
    out.broadcast(selected);
    if let Some(frame) = retire {
        out.broadcast(frame);
    }
    Ok(true)
}
