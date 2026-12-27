//! World processor indexes. Fetch uses group order, query walks each team's
//! spatial index. A copied @queries variable refers to the same result list.
use super::{ops::FetchKind, Expr, LObject, SensorValue, WorldView};
use crate::network::{
    buildings::construction::building_world_center,
    units::nearby::{Entry, Index},
    world::{team_core_snapshot, ControlledUnit, DynamicWorld},
};
use parking_lot::RwLock;
use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
};

#[derive(Clone, Debug, Default)]
pub struct Results(Arc<RwLock<Vec<LObject>>>);

impl PartialEq for Results {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Results {
    pub(super) fn replace(&self, items: Vec<LObject>) {
        *self.0.write() = items;
    }
    pub(super) fn at(&self, index: i32) -> LObject {
        self.0
            .read()
            .get(index as usize)
            .cloned()
            .unwrap_or(LObject::Null)
    }
    pub(super) fn len(&self) -> usize {
        self.0.read().len()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Unit,
    Building,
    Bullet,
}

#[derive(Clone, Debug)]
pub struct QuerySpec {
    pub result: usize,
    pub circle: bool,
    pub kind: Kind,
    pub team: Expr,
    pub bounds: [Expr; 4],
}

type Groups = BTreeMap<u8, Vec<Entry<i32>>>;
fn players(world: &DynamicWorld, team: Option<u8>) -> Vec<(u8, i32, ControlledUnit, bool)> {
    let mut roster: Vec<_> = world
        .players
        .iter()
        .filter(|p| team.is_none_or(|t| t == p.team))
        .map(|p| (p.player_id, p.team, p.unit_id, p.dead))
        .collect();
    roster.sort_unstable_by_key(|p| p.0);
    roster
        .into_iter()
        .map(|(_, team, id, dead)| {
            let body = world
                .player_sessions
                .get(&id)
                .map_or(ControlledUnit::Core, |s| s.controlled_unit);
            (team, id, body, dead)
        })
        .collect()
}

fn units(world: &DynamicWorld, team: Option<u8>, kind: Option<i16>) -> Groups {
    let mut groups = Groups::new();
    let mut add = |side: u8, id: i32, unit_type: i16, x: f32, y: f32| {
        if team.is_none_or(|t| t == side) && kind.is_none_or(|k| k == unit_type) {
            groups.entry(side).or_default().push(Entry {
                x,
                y,
                size: crate::game::content::unit_movement(unit_type).hit_size,
                value: id,
            });
        }
    };
    for id in world.active_unit_ids() {
        if let Some(u) = world.enemies.get(&id) {
            add(u.team, id, u.unit_type, u.x, u.y);
        }
    }
    for (side, id, body, dead) in players(world, team) {
        if !dead && body == ControlledUnit::Core {
            if let Some(p) = world.players.get(&id) {
                add(
                    side,
                    id,
                    crate::network::combat::avatar::core_ship_type(world, &p),
                    p.x,
                    p.y,
                );
            }
        }
    }
    groups
}

/// Map buildings enter in row order. Later builds carry their placement
/// generation. Include sleeping buildings and resolve mirrored map origins once.
fn buildings(world: &DynamicWorld, team: Option<u8>, kind: Option<i16>) -> Groups {
    let mut seen = HashSet::new();
    let mut ordered = vec![];
    let mut add = |position: i32, block: i16, side: u8, generation: u64| {
        if seen.insert(position)
            && block > 0
            && team.is_none_or(|t| t == side)
            && kind.is_none_or(|b| b == block)
        {
            ordered.push((generation, position.rotate_left(16), position, side, block));
        }
    };
    for t in world.tiles.iter() {
        add(t.position, t.block, t.team, t.generation);
    }
    for t in world.base_buildings.iter() {
        add(t.position, t.block, t.team, 0);
    }
    for side in world
        .team_core_lists
        .iter()
        .map(|t| *t.key())
        .collect::<Vec<_>>()
    {
        for core in team_core_snapshot(world, side) {
            add(core.position, core.block, side, 0);
        }
    }
    ordered.sort_unstable();
    let mut groups = Groups::new();
    for (_, _, position, side, block) in ordered {
        let (x, y) = building_world_center(position, block);
        let size = f32::from(crate::game::content::block_size(block)) * 8.;
        groups.entry(side).or_default().push(Entry {
            x,
            y,
            size,
            value: position,
        });
    }
    groups
}

impl WorldView<'_> {
    pub(super) fn query(
        &self,
        kind: Kind,
        circle: bool,
        team: Option<u8>,
        [x, y, w, h]: [f32; 4],
    ) -> Vec<LObject> {
        let groups = match kind {
            Kind::Unit => units(self.world, team, None),
            Kind::Building => buildings(self.world, team, None),
            // Both supported builds intentionally return no pooled bullets.
            Kind::Bullet => return vec![],
        };
        let rect = if circle {
            [x - w, y - w, 2. * w, 2. * w]
        } else {
            [x, y, w, h]
        };
        let mut hits = vec![];
        for entries in groups.into_values() {
            let tree = if kind == Kind::Unit {
                Index::team(self.world, &entries)
            } else {
                Index::buildings(self.world, &entries)
            };
            tree.visit_rect(&entries, rect, &mut |entry| {
                let inside =
                    !circle || crate::game::within(entry.x, entry.y, x, y, w + entry.size / 2.);
                hits.push(inside.then_some(entry.value));
            });
        }
        // The executor filters one unordered list after collecting every
        // team's rectangle. Each removal moves the last element to that index.
        if circle {
            let mut i = 0;
            while i < hits.len() {
                if hits[i].is_none() {
                    hits.swap_remove(i);
                } else {
                    i += 1;
                }
            }
        }
        hits.into_iter()
            .flatten()
            .map(if kind == Kind::Unit {
                LObject::Unit
            } else {
                LObject::Building
            })
            .collect()
    }

    pub(super) fn fetch(
        &self,
        kind: FetchKind,
        team: u8,
        index: i32,
        filter: &LObject,
    ) -> SensorValue {
        use FetchKind::*;
        let i = index as usize;
        let item = match kind {
            Player | PlayerCount => {
                let list = players(self.world, Some(team));
                if kind == PlayerCount {
                    return SensorValue::Num(list.len() as f64);
                }
                list.get(i).map(|&(_, id, body, dead)| match body {
                    ControlledUnit::Building(p) => LObject::Building(p),
                    ControlledUnit::Standard(u) => LObject::Unit(u),
                    ControlledUnit::Core if !dead => LObject::Unit(id),
                    ControlledUnit::Core => LObject::Null,
                })
            }
            Core | CoreCount => {
                let list = team_core_snapshot(self.world, team);
                if kind == CoreCount {
                    return SensorValue::Num(list.len() as f64);
                }
                list.get(i).map(|core| LObject::Building(core.position))
            }
            Unit | UnitCount => {
                let filter = if let LObject::UnitType(k) = filter {
                    Some(*k)
                } else {
                    None
                };
                let list = units(self.world, Some(team), filter)
                    .remove(&team)
                    .unwrap_or_default();
                if kind == UnitCount {
                    return SensorValue::Num(list.len() as f64);
                }
                list.get(i).map(|e| LObject::Unit(e.value))
            }
            Build | BuildCount => {
                let filter = if let LObject::Block(k) = filter {
                    Some(*k)
                } else {
                    None
                };
                let list = buildings(self.world, Some(team), filter)
                    .remove(&team)
                    .unwrap_or_default();
                if kind == BuildCount {
                    return SensorValue::Num(list.len() as f64);
                }
                list.get(i).map(|e| LObject::Building(e.value))
            }
        };
        SensorValue::Obj(item.unwrap_or(LObject::Null))
    }
}
