//! Team decisions run on their own interval. Combat, movement and the
//! network representation stay with the individual CommandAI controllers.
mod evaluation;

use super::{targeting, unit_hit_size};
use crate::{
    game::{
        content::{block_stats, unit_movement},
        unit_types::{core_block_unit_type, unit_stats},
        within,
    },
    network::{
        buildings::{construction::building_world_center, snapshot::is_core_block},
        economy::{default_unit_command, team_unit_cap},
        units::{
            acquire_command_control, fresh_command_order, nearby, spawn_unit_world,
            unit_is_player_controlled, unit_uses_command_ai, TeamRule,
        },
        world::{
            team_core_snapshot, DynamicWorld, EnemyUnit, ProjectileHit, UnitAuthority, UnitOrder,
        },
    },
    state::strategy::{Commander, Defense},
};
use std::collections::{HashMap, HashSet};

type Point = (f32, f32);

fn dist2(a: Point, b: Point) -> f32 {
    let (x, y) = (a.0 - b.0, a.1 - b.1);
    x * x + y * y
}

/// Only hits with a bullet source emit BuildDamageEvent. A marker is consumed
/// on the next decision, even if no defender can reach the area.
pub(crate) fn attacked(world: &DynamicWorld, team: u8, pos: i32, block: i16) {
    if !world.wave_rules.read().team_rule(team).rts_ai {
        return;
    }
    if let Some(mut state) = world.strategy.commanders.get_mut(&team) {
        state.damaged.insert(pos, block);
    }
}

fn due(last: &mut f32, now: f32, period: f32) -> bool {
    if now < *last || now - *last >= period {
        *last = now;
        true
    } else {
        false
    }
}

fn active(world: &DynamicWorld, team: u8) -> bool {
    let waves = {
        let rules = world.wave_rules.read();
        rules.waves_enabled && team == rules.wave_team
    };
    waves
        || !team_core_snapshot(world, team).is_empty()
        || world.tiles.iter().any(|b| b.team == team && b.block > 0)
        || world
            .base_buildings
            .iter()
            .any(|b| b.team == team && b.block > 0)
        || team == 6 && world.enemies.iter().any(|u| u.team == team)
}

pub(crate) fn update(world: &DynamicWorld) -> bool {
    let mut teams = {
        let rules = world.wave_rules.read();
        if rules.editor {
            return false;
        }
        rules
            .team_rules
            .iter()
            .filter(|(_, r)| r.rts_ai)
            .map(|(&team, r)| (team, r.clone()))
            .collect::<Vec<_>>()
    };
    if teams.is_empty() {
        return false;
    }
    teams.sort_by_key(|v| v.0);
    let mut changed = false;
    let now = *world.game_state.simulation_time.read();
    for (team, rule) in teams {
        if !active(world, team) {
            continue;
        }
        let damage = {
            let mut commander = world.strategy.commanders.entry(team).or_insert_with(|| {
                let phase = world.game_state.extras.destruction.lock().rand.next_float() * 120.;
                Commander {
                    last_update: now - phase,
                    ..Default::default()
                }
            });
            if !due(&mut commander.last_update, now, 120.) {
                continue;
            }
            std::mem::take(&mut commander.damaged)
        };
        changed |= assign(world, team, &rule, damage);
        if rule.ai_core_spawn
            && world
                .strategy
                .commanders
                .get_mut(&team)
                .is_some_and(|mut c| due(&mut c.last_spawn, now, 420.))
        {
            changed |= reinforce(world, team);
        }
    }
    changed
}

fn reinforce(world: &DynamicWorld, team: u8) -> bool {
    let cores = team_core_snapshot(world, team);
    let Some(first) = cores.first() else {
        return false;
    };
    let Some(kind) = core_block_unit_type(first.block) else {
        return false;
    };
    let count = world
        .enemies
        .iter()
        .filter(|u| u.team == team && u.unit_type == kind)
        .count();
    if count >= cores.len() {
        return false;
    }
    // Unit creation initializes the controller timers before the core is drawn.
    let Some(id) = spawn_unit_world(world, kind, team, 0., 0., 0.) else {
        return false;
    };
    let index = world
        .game_state
        .extras
        .destruction
        .lock()
        .rand
        .below(cores.len() as u32);
    let core = cores[index as usize];
    if let Some(mut u) = world.enemies.get_mut(&id) {
        (u.x, u.y) = building_world_center(core.position, core.block);
    }
    true
}

#[derive(Clone, Copy)]
struct Member {
    id: i32,
    kind: i16,
    at: Point,
    health: f32,
    flagged: bool,
    flying: bool,
    idle: bool,
    attacking: bool,
}

fn member(world: &DynamicWorld, u: &EnemyUnit) -> Member {
    let idle = matches!(
        u.authority,
        UnitAuthority::Command | UnitAuthority::DefaultAi
    ) && unit_uses_command_ai(Some(world), u)
        && !unit_is_player_controlled(world, u.id)
        && world
            .unit_orders
            .get(&u.id)
            .is_none_or(|o| o.target_kind == 0 && o.target_x.is_none() && o.queue.is_empty());
    let target = world
        .game_state
        .extras
        .weapons
        .get(&u.id)
        .and_then(|w| w.tracking.main);
    let attacking = idle
        && target
            .and_then(|lock| targeting::locked(world, u.team, lock.hit))
            .is_some_and(|t| {
                let range = unit_stats(u.unit_type).map_or(0., |s| s.max_range);
                within(u.x, u.y, t.point.0, t.point.1, range + 10.)
            });
    Member {
        id: u.id,
        kind: u.unit_type,
        at: (u.x, u.y),
        health: u.health,
        flagged: u.flag != 0.,
        flying: u.elevation >= 0.09,
        idle,
        attacking,
    }
}

fn assign(world: &DynamicWorld, team: u8, rule: &TeamRule, damage: HashMap<i32, i16>) -> bool {
    let members: Vec<_> = world
        .active_unit_ids()
        .into_iter()
        .filter_map(|id| {
            let u = world
                .enemies
                .get(&id)
                .filter(|u| u.team == team && u.health > 0.)?
                .clone();
            Some(member(world, &u))
        })
        .collect();
    if !members.iter().any(|m| m.idle && !m.attacking) {
        return false;
    }
    let locations = members
        .iter()
        .map(|m| nearby::Entry {
            x: m.at.0,
            y: m.at.1,
            size: unit_hit_size(m.kind),
            value: m.id,
        })
        .collect::<Vec<_>>();
    let tree = nearby::Index::team(world, &locations);
    let mut used = vec![false; members.len()];
    let mut assigned = HashSet::new();
    let mut changed = false;
    let mut matches = Vec::new();
    let mut fringe = Vec::new();
    let mut group = Vec::new();
    let field = evaluation::Field::new(world, team);
    for (i, leader) in members.iter().enumerate() {
        if std::mem::replace(&mut used[i], true) || !leader.idle || leader.attacking {
            continue;
        }
        group.clear();
        group.push(*leader);
        fringe.push(i);
        let size = 60. + 1.5 * unit_hit_size(leader.kind);
        while let Some(next) = fringe.pop() {
            let query = nearby::Entry {
                size,
                ..locations[next]
            };
            matches.clear();
            tree.intersect(&locations, &query, &mut matches);
            for &j in &matches {
                let m = members[j];
                if !used[j] && m.idle && m.flagged == leader.flagged {
                    used[j] = true;
                    fringe.push(j);
                    group.push(m);
                }
            }
        }
        let squad = Squad::new(&group);
        let defense = squad.defend(world, team, &damage, &field);
        let goal = if let Some(cover) = defense {
            cover
        } else if let Some(site) = field.attack(world, &squad, rule, &mut assigned) {
            Goal::Attack(site.pos)
        } else {
            continue;
        };
        for m in &group {
            changed |= issue(world, team, *m, goal);
        }
    }
    changed
}

struct Squad<'a> {
    members: &'a [Member],
    center: Point,
    health: f32,
    dps: f32,
    air: bool,
    ground: bool,
    naval: bool,
}

#[derive(Clone, Copy)]
enum Goal {
    Attack(i32),
    Cover(Point, i32, bool),
    Battery(i32, bool),
}

impl<'a> Squad<'a> {
    fn new(members: &'a [Member]) -> Self {
        let mut result = Self {
            members,
            center: (0., 0.),
            health: 0.,
            dps: 0.,
            air: true,
            ground: true,
            naval: unit_stats(members[0].kind).is_some_and(|s| s.water_move),
        };
        for m in members {
            result.center.0 += m.at.0;
            result.center.1 += m.at.1;
            result.health += m.health;
            if let Some(s) = unit_stats(m.kind) {
                result.dps += s.dps_estimate;
                result.air &= s.target_air;
                result.ground &= s.target_ground;
            }
        }
        result.center.0 /= members.len() as f32;
        result.center.1 /= members.len() as f32;
        result
    }

    fn defend(
        &self,
        world: &DynamicWorld,
        team: u8,
        damage: &HashMap<i32, i16>,
        field: &evaluation::Field,
    ) -> Option<Goal> {
        if self.naval {
            return None;
        }
        let (_, point, core, score) = damage
            .iter()
            .map(|(&pos, &block)| {
                let p = building_world_center(pos, block);
                let core = is_core_block(block);
                (pos, p, core, if core { -1. } else { dist2(self.center, p) })
            })
            .min_by(|a, b| a.3.total_cmp(&b.3).then(a.0.cmp(&b.0)))?;
        let quorum = world.wave_rules.read().team_rule(team).rts_min_squad;
        if score >= 1_000_000. && !self.members[0].flagged && (self.members.len() as i32) < quorum {
            return None;
        }
        let attacker = targeting::enemy_unit(world, team, self.air, self.ground, |u, _, t| {
            let hit = unit_hit_size(u.unit_type);
            let d = dist2(t.point, point) - hit * hit;
            (d < 350. * 350.).then_some(d)
        });
        if let Some(hit @ (ProjectileHit::Unit(id) | ProjectileHit::Player(id))) = attacker {
            let at = targeting::locked(world, team, hit)?.point;
            return Some(Goal::Cover(at, id, core));
        }
        field.threat(point).map(|pos| Goal::Battery(pos, core))
    }
}

fn issue(world: &DynamicWorld, team: u8, m: Member, goal: Goal) -> bool {
    let (kind, target, point, defense, flag) = match goal {
        Goal::Attack(pos) => (1, pos, None, None, true),
        Goal::Battery(pos, core) => (1, pos, None, Some(Defense::Target(1, pos)), !core),
        Goal::Cover(at, id, core) => {
            if impassable(world, m.kind, team, at) {
                (2, id, None, Some(Defense::Target(2, id)), !core)
            } else {
                (0, -1, Some(at), Some(Defense::Position(at.0, at.1)), !core)
            }
        }
    };
    let mut order = world
        .unit_orders
        .entry(m.id)
        .or_insert_with(|| fresh_command_order(m.id, default_unit_command(m.kind)));
    if order.target_kind != 0 || order.target_x.is_some() || !order.queue.is_empty() {
        return false;
    }
    order.target_kind = kind;
    order.target_id = target;
    order.target_x = point.map(|p| p.0);
    order.target_y = point.map(|p| p.1);
    drop(order);
    world.strategy.units.entry(m.id).or_default().defense = defense;
    acquire_command_control(world, m.id);
    if flag {
        if let Some(mut u) = world.enemies.get_mut(&m.id) {
            u.flag = 1.;
        }
    }
    true
}

pub(super) fn impassable(world: &DynamicWorld, kind: i16, team: u8, point: Point) -> bool {
    use super::enemy::{control_costs, navigation_index, world_to_tile, NavigationClass};
    let class = NavigationClass::for_unit(kind);
    if unit_movement(kind).flying || class == NavigationClass::Naval {
        return false;
    }
    let Some(i) = navigation_index(world, world_to_tile(point.0), world_to_tile(point.1)) else {
        return false;
    };
    control_costs(world, class, team).terrain[i] >= super::enemy::NO_PATH
}

/// Discard an old defensive stop when a player takes over an order.
pub(super) fn defense(world: &DynamicWorld, order: &UnitOrder) -> Option<Defense> {
    let mut memory = world.strategy.units.get_mut(&order.unit_id)?;
    let stop = memory.defense?;
    let active = match stop {
        Defense::Position(x, y) => {
            order.target_kind == 0 && order.target_x.zip(order.target_y) == Some((x, y))
        }
        Defense::Target(kind, id) => order.target_kind == kind && order.target_id == id,
    };
    if !active {
        memory.defense = None;
    }
    active.then_some(stop)
}

/// Failed paths are remembered by the controller. Another member can
/// still select the building later when it joins a different squad.
pub(super) fn reject_path(
    world: &DynamicWorld,
    u: &EnemyUnit,
    order: &UnitOrder,
    goal: Point,
    unreachable: bool,
) -> bool {
    if !world.strategy.units.contains_key(&u.id) {
        return false;
    }
    let mode = *world.game_state.mode.read();
    let ai = {
        let rules = world.wave_rules.read();
        rules.team_is_ai(u.team, mode, rules.pvp) && rules.team_rule(u.team).rts_ai
    };
    if !ai || !(unreachable || impassable(world, u.unit_type, u.team, goal)) {
        return false;
    }
    if order.target_kind == 1 {
        world
            .strategy
            .units
            .entry(u.id)
            .or_default()
            .unreachable
            .insert(order.target_id);
    }
    crate::network::units::unit_orders::advance_unit_order(world, u.id);
    true
}

#[cfg(test)]
pub(crate) fn estimate(world: &DynamicWorld, team: u8, ids: &[i32], dest: Point) -> f32 {
    let group: Vec<_> = ids
        .iter()
        .map(|id| {
            let u = world.enemies.get(id).unwrap().clone();
            member(world, &u)
        })
        .collect();
    evaluation::Field::new(world, team).weight(&Squad::new(&group), dest)
}
