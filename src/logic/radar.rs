//! RadarI reads a team quadtree in traversal order. Equal scores keep
//! the first body. Each instruction retains its own building scan clock,
//! while unit results live and expire on the unit's LogicAI.
use super::{ExecutorState, LObject, LVar, RadarSort, RadarSpec, RadarTarget, WorldView};
use crate::{
    game::{building::FORCE, content::block_stats, status::STATUS_BOSS, unit_types::unit_stats},
    network::{
        buildings::{construction::building_world_center, turret},
        combat::{avatar, force, unit_can_shoot, unit_hit_size},
        units::{
            self,
            nearby::{self, Entry},
            StatusContainer,
        },
        world::{DynamicTile, EnemyUnit, UnitAuthority},
    },
};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq)]
enum Origin {
    Building(i32, u64),
    Unit(i32),
}

#[derive(Default)]
pub(super) struct History {
    origin: Option<Origin>,
    target: Option<i32>,
    last_interval: f32,
}

struct Source {
    origin: Origin,
    team: u8,
    x: f32,
    y: f32,
    range: f32,
}

fn range(tile: &DynamicTile) -> Option<f32> {
    if tile.block == FORCE.block {
        return Some(force::radius(tile));
    }
    let base = block_stats(tile.block).range;
    if base <= 0. {
        return None;
    }
    let ammo = turret::item_ammo(tile.block, tile.stored_item)
        .or_else(|| turret::liquid_ammo(tile.block, tile.stored_liquid));
    Some(base + ammo.map_or(0., |a| a.range_change))
}

#[derive(Clone, Copy)]
struct Candidate {
    id: i32,
    score: Option<f32>,
}

impl Source {
    fn candidate(
        &self,
        u: &EnemyUnit,
        player: bool,
        filters: &[RadarTarget; 3],
        sort: RadarSort,
    ) -> Option<f32> {
        let stats = unit_stats(u.unit_type)?;
        if self.origin == Origin::Unit(u.id)
            || !(stats.targetable || stats.vulnerable_with_payloads && !u.payloads.is_empty())
        {
            return None;
        }
        let dx = self.x - u.x;
        let dy = self.y - u.y;
        let d2 = dx * dx + dy * dy;
        if d2 >= self.range * self.range {
            return None;
        }
        for filter in filters {
            let ok = match filter {
                RadarTarget::Any => true,
                RadarTarget::Enemy => u.team != self.team && u.team != 0,
                RadarTarget::Ally => u.team == self.team,
                RadarTarget::Player => player,
                RadarTarget::Attacker => unit_can_shoot(u),
                RadarTarget::Ground => units::unit_is_grounded(u.elevation),
                RadarTarget::Flying => units::unit_is_flying(u.elevation),
                RadarTarget::Boss => {
                    u.status_effect == STATUS_BOSS
                        || u.statuses.iter().any(|s| s.effect == STATUS_BOSS)
                }
            };
            if !ok {
                return None;
            }
        }
        Some(match sort {
            RadarSort::Distance => -d2,
            RadarSort::Health => u.health,
            RadarSort::Shield => u.shield,
            RadarSort::Armor => u.status_aggregate().armor_override.unwrap_or(stats.armor),
            RadarSort::MaxHealth => stats.health,
            RadarSort::X => u.x,
            RadarSort::Y => u.y,
        })
    }
}

impl WorldView<'_> {
    fn radar_source(&self, from: &LVar, privileged: bool) -> Option<Source> {
        let team = self.processor_team();
        match from.objval {
            LObject::Building(pos) => {
                let t = self.world.tiles.get(&pos)?;
                if !privileged
                    && (t.team != team || crate::game::content::block_placement(t.block).privileged)
                {
                    return None;
                }
                let (x, y) = building_world_center(pos, t.block);
                Some(Source {
                    origin: Origin::Building(pos, t.generation),
                    team: t.team,
                    x,
                    y,
                    range: range(&t)?,
                })
            }
            LObject::Unit(id) => {
                let u = self.world.enemies.get(&id)?;
                if u.health <= 0. || (!privileged && u.team != team) {
                    return None;
                }
                Some(Source {
                    origin: Origin::Unit(id),
                    team: u.team,
                    x: u.x,
                    y: u.y,
                    range: unit_stats(u.unit_type)?.max_range,
                })
            }
            _ => None,
        }
    }

    /// Query without retaining a processor instruction.
    #[cfg(test)]
    pub fn radar_find(
        &self,
        from: &LVar,
        filters: &[RadarTarget; 3],
        sort: RadarSort,
        order: f64,
    ) -> Option<i32> {
        let source = self.radar_source(from, false)?;
        self.scan(&source, filters, sort, order.abs() >= 0.00001)
    }

    pub(super) fn radar_instruction(
        &self,
        state: &mut ExecutorState,
        from: &LVar,
        spec: &RadarSpec,
        forward: bool,
    ) -> Option<i32> {
        let source = self.radar_source(from, state.privileged)?;
        let key = (state.instance_id, state.counter);
        let history = state.radar.entry(state.counter).or_default();
        let scan = || self.scan(&source, &spec.targets, spec.sort, forward);
        let result = match source.origin {
            Origin::Building(..) => {
                let now = *self.world.game_state.simulation_time.read();
                let due = now < history.last_interval || now - history.last_interval >= 30.;
                if due {
                    history.last_interval = now;
                }
                if !due && history.origin == Some(source.origin) {
                    return history.target;
                }
                scan()
            }
            Origin::Unit(id) => {
                if state.bound_unit != Some(id)
                    || !units::check_logic_control(
                        self.world,
                        state.bound_unit,
                        self.processor_pos,
                        self.processor_team(),
                        state.privileged,
                        false,
                    )
                {
                    return None;
                }
                let controls = &self.world.game_state.extras.logic_controls;
                if let Some(found) = controls.get(&id).and_then(|c| c.radars.get(&key).copied()) {
                    return found;
                }
                let found = scan();
                controls.entry(id).or_default().radars.insert(key, found);
                found
            }
        };
        history.origin = Some(source.origin);
        history.target = result;
        result
    }

    fn scan(
        &self,
        source: &Source,
        filters: &[RadarTarget; 3],
        sort: RadarSort,
        forward: bool,
    ) -> Option<i32> {
        let mut teams = BTreeMap::<u8, Vec<Entry<Candidate>>>::new();
        let enemies = filters.contains(&RadarTarget::Enemy);
        let allies = filters.contains(&RadarTarget::Ally);
        let mut add = |u: &EnemyUnit, player: bool| {
            if u.health <= 0.
                || (enemies && u.team == source.team)
                || (allies && u.team != source.team)
            {
                return;
            }
            // Include even out-of-range bodies in the index. They can force
            // a node to split and change the order of tied candidates.
            teams.entry(u.team).or_default().push(Entry {
                x: u.x,
                y: u.y,
                size: unit_hit_size(u.unit_type),
                value: Candidate {
                    id: u.id,
                    score: source.candidate(u, player, filters, sort),
                },
            });
        };
        for id in self.world.active_unit_ids() {
            if let Some(u) = self.world.enemies.get(&id) {
                add(&u, matches!(u.authority, UnitAuthority::Player { .. }));
            }
        }
        let mut players: Vec<_> = self.world.players.iter().map(|p| p.unit_id).collect();
        players.sort_unstable();
        for id in players {
            if let Some(body) = avatar::body(self.world, id) {
                add(&body, true);
            }
        }
        let mut best = None;
        for entries in teams.into_values() {
            for entry in nearby::order(self.world, entries) {
                if let Some(score) = entry.value.score {
                    let value = if forward { score } else { -score };
                    if best.is_none_or(|(_, old)| value > old) {
                        best = Some((entry.value.id, value));
                    }
                }
            }
        }
        best.map(|(id, _)| id)
    }
}
