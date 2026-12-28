//! Per-recipient entity replication. A hidden unit needs an explicit
//! removal packet so a previously visible copy cannot remain on screen.
use super::{
    auth::player_team,
    encode::{self, frame_generated_packet},
};
use crate::network::protocol::connection_for_player;
use crate::network::{
    codec::Writes,
    fog,
    outbound::FrameEmit,
    protocol::{ENTITY_SNAPSHOT_PACKET_ID, HIDDEN_SNAPSHOT_PACKET_ID},
    world::{DynamicWorld, EnemyUnit, PlayerCombatState, SessionPlayer},
};
use std::{collections::BTreeMap, io::Result};

#[derive(Clone, Copy)]
pub(crate) enum Scope<'a> {
    All,
    Players,
    Units,
    Single(&'a SessionPlayer, Option<&'a PlayerCombatState>),
}

#[derive(Default)]
pub(crate) struct View {
    pub(super) team: Option<u8>,
    hidden: Vec<i32>,
}

impl View {
    pub fn new(world: &DynamicWorld, team: Option<u8>) -> Self {
        Self {
            team: team.filter(|&t| fog::applies(&world.wave_rules.read(), t)),
            hidden: Vec::new(),
        }
    }

    pub(super) fn hide_unit(
        &mut self,
        world: &DynamicWorld,
        u: &EnemyUnit,
        controller: Option<&SessionPlayer>,
    ) -> bool {
        if u.block_unit() {
            return true;
        }
        let Some(team) = self.team else { return false };
        if fog::visible(world, team, u) || firing(world, u, controller) {
            return false;
        }
        self.hidden.push(u.id);
        true
    }

    pub(super) fn hide_avatar(
        &mut self,
        world: Option<&DynamicWorld>,
        player: &SessionPlayer,
        owner: u8,
        kind: i16,
        pos: (f32, f32),
        shooting: bool,
    ) -> bool {
        let (Some(world), Some(team)) = (world, self.team) else {
            return false;
        };
        if shooting
            || team == owner
            || world.strategy.fog.read().sees_unit(
                team,
                pos.0,
                pos.1,
                crate::game::content::unit_movement(kind).hit_size,
            )
        {
            return false;
        }
        self.hidden.push(player.unit_id);
        true
    }

    fn append_hidden(&mut self, frames: &mut Vec<(u8, Vec<u8>)>) -> Result<()> {
        // TypeIO.writeIntSeq uses a 32-bit count followed by 32-bit IDs.
        self.hidden.sort_unstable();
        self.hidden.dedup();
        let limit = super::outbound::MAX_SNAPSHOT_SIZE / 4 - 1;
        for ids in self.hidden.chunks(limit) {
            let mut payload = Vec::with_capacity((ids.len() + 1) * 4);
            payload.write_i(ids.len() as i32)?;
            for &id in ids {
                payload.write_i(id)?;
            }
            frames.push((HIDDEN_SNAPSHOT_PACKET_ID, payload));
        }
        Ok(())
    }
}

/// Firing exposes the unit to other teams even outside the current field.
/// Use the same trigger reported in the synchronized weapon state.
pub(crate) fn firing(
    world: &DynamicWorld,
    u: &EnemyUnit,
    controller: Option<&SessionPlayer>,
) -> bool {
    if let Some(player) = controller {
        return player.shooting;
    }
    if let Some(c) = world.game_state.extras.logic_controls.get(&u.id) {
        return c.shooting;
    }
    world
        .game_state
        .extras
        .weapons
        .get(&u.id)
        .filter(|w| w.kind == u.unit_type)
        .is_some_and(|w| w.mounts.iter().any(|m| m.command.shoot))
}

/// Full world transfers use the same per-team visibility as the subsequent
/// snapshots. Avoid adding a player's core body while they pilot another
/// unit, including during a reconnect.
pub(crate) fn world_units(world: &DynamicWorld, team: u8) -> Vec<EnemyUnit> {
    snapshot_units(world, Some(team))
}

/// A native save also includes connected players' physical core units.
/// Their session-local controllers need not exist when read back.
pub(crate) fn snapshot_units(world: &DynamicWorld, team: Option<u8>) -> Vec<EnemyUnit> {
    let mut view = View::new(world, team);
    let mut units = Vec::new();
    for id in world.active_unit_ids() {
        let Some(unit) = world.enemies.get(&id).map(|t| t.value().clone()) else {
            continue;
        };
        let controller = view.team.and_then(|_| {
            crate::network::units::controller::controlling_session_for_unit(world, id)
        });
        if !view.hide_unit(world, &unit, controller.as_ref()) {
            units.push(unit);
        }
    }
    let mut players: Vec<_> = world
        .player_sessions
        .iter()
        .map(|p| p.value().clone())
        .collect();
    players.sort_unstable_by_key(|p| p.id);
    for player in players {
        let Some(mut body) = crate::network::combat::avatar::body(world, player.unit_id) else {
            continue;
        };
        if view.hide_avatar(
            Some(world),
            &player,
            body.team,
            body.unit_type,
            (body.x, body.y),
            player.shooting,
        ) {
            continue;
        }
        body.build_plans = encode::player_builder_plans(&player, Some(world));
        body.update_building = player.building;
        units.push(body);
    }
    units
}

pub(crate) fn frames(
    world: &DynamicWorld,
    team: Option<u8>,
    scope: Scope<'_>,
) -> Result<Vec<(u8, Vec<u8>)>> {
    visible_frames(world, View::new(world, team), scope)
}

pub(super) fn visible_frames(
    world: &DynamicWorld,
    mut view: View,
    scope: Scope<'_>,
) -> Result<Vec<(u8, Vec<u8>)>> {
    let mut result = Vec::new();
    let mut batch = super::snapshots::Entities::default();
    match scope {
        Scope::Single(player, combat) => {
            result.push((
                ENTITY_SNAPSHOT_PACKET_ID,
                encode::player_for_view(player, combat, Some(world), &mut view)?,
            ));
        }
        Scope::All | Scope::Players => {
            let mut players: Vec<_> = world.player_sessions.iter().map(|s| s.clone()).collect();
            players.sort_unstable_by_key(|s| s.unit_id);
            for player in players {
                let combat = world.players.get(&player.unit_id).map(|p| p.clone());
                if matches!(scope, Scope::All) {
                    encode::append_player(
                        &player,
                        combat.as_ref(),
                        Some(world),
                        &mut view,
                        &mut batch,
                    )?;
                } else {
                    result.push((
                        ENTITY_SNAPSHOT_PACKET_ID,
                        encode::player_for_view(&player, combat.as_ref(), Some(world), &mut view)?,
                    ));
                }
            }
        }
        Scope::Units => {}
    }
    if matches!(scope, Scope::Units | Scope::All) {
        for payload in encode::units_for_view(world, &mut view, batch)? {
            result.push((ENTITY_SNAPSHOT_PACKET_ID, payload));
        }
    }
    view.append_hidden(&mut result)?;
    Ok(result)
}

/// Immediate control, team and death updates use the same filters as
/// periodic snapshots. Build a team's packet once, then fan it out.
pub(crate) fn emit(world: &DynamicWorld, out: &dyn FrameEmit, scope: Scope<'_>) -> Result<()> {
    if !world.wave_rules.read().fog {
        for (kind, data) in frames(world, None, scope)? {
            out.broadcast(frame_generated_packet(kind, &data, true)?);
        }
        return Ok(());
    }
    let sessions: Vec<_> = world.player_sessions.iter().map(|p| p.clone()).collect();
    let mut recipients = BTreeMap::<u8, Vec<i32>>::new();
    for session in sessions {
        recipients
            .entry(player_team(world, &session))
            .or_default()
            .push(connection_for_player(session.id));
    }
    for (team, connections) in recipients {
        for (kind, data) in frames(world, Some(team), scope)? {
            let packet = frame_generated_packet(kind, &data, true)?;
            for &connection in &connections {
                out.enqueue_to(connection, packet.clone(), false);
            }
        }
    }
    Ok(())
}
