//! Team lists observed by mlog's indexed reads. The game takes a membership
//! snapshot before updating units and buildings. Only membership and order
//! are frozen. A player's selected body and all sensor values remain live.
use super::LObject;
use crate::network::{
    combat::avatar::core_ship_type,
    world::{ControlledUnit, DynamicWorld},
};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug)]
pub(super) struct Member {
    pub id: i32,
    pub kind: i16,
}

#[derive(Clone, Copy, Debug)]
struct Player {
    id: i32,
    slot: i32,
}

impl Player {
    fn body(&self, world: &DynamicWorld) -> Option<LObject> {
        let current = world
            .player_sessions
            .get(&self.slot)
            .filter(|s| s.id == self.id)
            .map(|s| (s.unit_id, s.controlled_unit))
            .or_else(|| {
                world
                    .player_sessions
                    .iter()
                    .find(|s| s.id == self.id)
                    .map(|s| (s.unit_id, s.controlled_unit))
            })?;
        match current {
            (_, ControlledUnit::Building(pos)) => Some(LObject::Building(pos)),
            (_, ControlledUnit::Standard(unit)) => Some(LObject::Unit(unit)),
            (slot, ControlledUnit::Core) => world
                .players
                .get(&slot)
                .filter(|p| !p.dead && p.player_id == self.id)
                .map(|_| LObject::Unit(slot)),
        }
    }
}

#[derive(Default, Debug)]
struct Team {
    units: Vec<Member>,
    typed: HashMap<i16, Vec<Member>>,
    players: Vec<Player>,
}

#[derive(Default, Debug)]
pub(crate) struct Roster(HashMap<u8, Team>);

impl Roster {
    fn add(&mut self, team: u8, id: i32, kind: i16) {
        let group = self.0.entry(team).or_default();
        let body = Member { id, kind };
        group.units.push(body);
        group.typed.entry(kind).or_default().push(body);
    }

    fn capture(world: &DynamicWorld) -> Self {
        let mut roster = Self::default();
        let mut bodies: HashMap<_, _> = world
            .enemies
            .iter()
            .map(|u| (u.id, (u.team, u.unit_type)))
            .collect();
        for wreck in world.game_state.extras.destruction.lock().visible_falls() {
            let u = &wreck.unit;
            bodies.insert(u.id, (u.team, u.unit_type));
        }
        let mut pilots = HashMap::new();
        // Pending connection profiles are absent from both entity groups.
        let sessions: Vec<_> = world
            .player_sessions
            .iter()
            .map(|s| (s.id, s.unit_id, s.controlled_unit))
            .collect();
        for (id, slot, control) in sessions {
            let Some(p) = world.players.get(&slot).filter(|p| p.player_id == id) else {
                continue;
            };
            pilots.insert(id, (p.team, Player { id, slot }));
            if !p.dead && control == ControlledUnit::Core {
                bodies.insert(slot, (p.team, core_ship_type(world, &p)));
            }
        }
        for id in world.strategy.player_order.lock().iter() {
            if let Some((side, player)) = pilots.remove(id) {
                roster.0.entry(side).or_default().players.push(player);
            }
        }
        let mut extra: Vec<_> = pilots.into_values().collect();
        extra.sort_unstable_by_key(|p| p.1.id);
        for (side, player) in extra {
            roster.0.entry(side).or_default().players.push(player);
        }
        for &id in world.unit_group_order.lock().iter() {
            if let Some((side, kind)) = bodies.remove(&id) {
                roster.add(side, id, kind);
            }
        }
        // Legacy fixtures may predate group order. Use a stable fallback.
        let mut extra: Vec<_> = bodies.into_iter().collect();
        extra.sort_unstable_by_key(|&(id, _)| id);
        for (id, (side, kind)) in extra {
            roster.add(side, id, kind);
        }
        roster
    }
}

/// Outside a simulation step, e.g. during map initialization, an
/// instruction sees the entities added up to that point.
fn read<T>(world: &DynamicWorld, f: impl FnOnce(&Roster) -> T) -> T {
    let frame = world.strategy.logic_roster.read();
    if let Some(teams) = frame.as_ref() {
        return f(teams);
    }
    drop(frame);
    f(&Roster::capture(world))
}

pub(crate) fn begin(world: &DynamicWorld) {
    if !world.logic_executors.is_empty()
        || !world.wave_rules.read().objectives.is_empty()
        || world
            .tiles
            .iter()
            .any(|t| t.processor().is_some_and(|p| p.accumulator >= 1.))
    {
        let roster = Roster::capture(world);
        *world.strategy.logic_roster.write() = Some(roster);
    }
}

pub(crate) fn end(world: &DynamicWorld) {
    *world.strategy.logic_roster.write() = None;
}

pub(super) fn units<T>(
    world: &DynamicWorld,
    team: u8,
    kind: Option<i16>,
    f: impl FnOnce(&[Member]) -> T,
) -> T {
    read(world, |roster| {
        let units = roster.0.get(&team).and_then(|t| match kind {
            None => Some(&t.units),
            Some(k) => t.typed.get(&k),
        });
        f(units.map_or(&[], Vec::as_slice))
    })
}

/// Each radar builds its team trees in entity group order. Read the
/// membership snapshot used by fetch, retaining the order of equal scores.
pub(super) fn each_team(world: &DynamicWorld, mut visit: impl FnMut(u8, &[Member])) {
    read(world, |roster| {
        let mut teams: Vec<_> = roster.0.iter().collect();
        teams.sort_unstable_by_key(|&(&id, _)| id);
        for (&id, team) in teams {
            if !team.units.is_empty() {
                visit(id, &team.units);
            }
        }
    });
}

pub(super) fn players(
    world: &DynamicWorld,
    team: u8,
    index: Option<usize>,
) -> (usize, Option<LObject>) {
    let (count, player) = read(world, |roster| {
        let Some(t) = roster.0.get(&team) else {
            return (0, None);
        };
        (
            t.players.len(),
            index.and_then(|i| t.players.get(i).copied()),
        )
    });
    (count, player.and_then(|p| p.body(world)))
}
