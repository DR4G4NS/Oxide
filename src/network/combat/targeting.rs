//! Weapon searches use the hitbox edge of a building. The range check for
//! an already locked target is independent of the index search interval.
use super::aim::Target;
use crate::game::content::{block_health, block_stats, block_under_bullets};
use crate::network::{
    buildings::{
        construction::{building_world_center, effective_block},
        snapshot::{dynamic_tile_health, is_core_block},
    },
    world::{registered_core_teams, team_core_snapshot, DynamicWorld, EnemyUnit, ProjectileHit},
};
use crate::state::weapons::Lock;

type Point = (f32, f32);

#[derive(Clone, Copy, Debug)]
pub(super) struct Structure {
    pub pos: i32,
    pub team: u8,
    pub block: i16,
    pub health: f32,
    pub max_health: f32,
}
impl Structure {
    pub fn target(self) -> Target {
        let (x, y) = building_world_center(self.pos, self.block);
        Target {
            radius: f32::from(block_stats(self.block).size) * 4.0,
            ..Target::position(x, y)
        }
    }
    pub fn id(self) -> ProjectileHit {
        if is_core_block(self.block) {
            ProjectileHit::Core(self.team, self.pos)
        } else {
            ProjectileHit::Building(self.pos)
        }
    }
    fn from_tile(pos: i32, team: u8, block: i16, health: f32) -> Self {
        Self {
            pos,
            team,
            block,
            health,
            max_health: block_health(block),
        }
    }
}

pub(super) fn visit_cores(world: &DynamicWorld, mut emit: impl FnMut(Structure)) {
    let default = world.wave_rules.read().default_team;
    let mut registered = false;
    for team in registered_core_teams(world) {
        for core in team_core_snapshot(world, team) {
            // A captured core can occupy the original spawn. The legacy
            // pointer must never create a second, hostile core at this tile.
            registered |= team == default || core.position == world.core_position;
            emit(Structure {
                pos: core.position,
                team,
                block: core.block,
                health: core.health,
                max_health: core.max_health,
            });
        }
    }
    // A legacy single-core fixture only has a spawn and a health mirror.
    // On a map the mirror belongs to Sharded, even if the default team is
    // someone else and has just lost its last core.
    if !world.strategy.map_has_cores && !registered && world.core_position >= 0 {
        let block = effective_block(world, world.core_position);
        emit(Structure {
            pos: world.core_position,
            team: default,
            block: if is_core_block(block) { block } else { 339 },
            health: *world.game_state.core_health.read(),
            max_health: world.core_max_health,
        });
    }
}

pub(super) fn structure(world: &DynamicWorld, hit: ProjectileHit) -> Option<Structure> {
    let s = match hit {
        ProjectileHit::Core(team, pos) => {
            let mut found = None;
            visit_cores(world, |s| {
                if s.team == team && s.pos == pos {
                    found = Some(s)
                }
            });
            found
        }
        ProjectileHit::Building(pos) => world
            .tiles
            .get(&pos)
            .map(|t| Structure::from_tile(pos, t.team, t.block, dynamic_tile_health(&t)))
            .or_else(|| {
                world
                    .base_buildings
                    .get(&pos)
                    .map(|t| Structure::from_tile(pos, t.team, t.block, t.health))
            }),
        _ => None,
    };
    s.filter(|t| t.health > 0.0 && t.block > 0)
}

/// Occupation of a tile can change between two AI target searches.
pub(super) fn lock_on(world: &DynamicWorld, hit: ProjectileHit) -> Lock {
    let generation = match hit {
        ProjectileHit::Building(pos) | ProjectileHit::Core(_, pos) => {
            world.tiles.get(&pos).map_or(0, |t| t.generation)
        }
        _ => 0,
    };
    Lock { hit, generation }
}

pub(super) fn resolve_lock(world: &DynamicWorld, team: u8, lock: Lock) -> Option<Target> {
    if lock_on(world, lock.hit).generation != lock.generation {
        return None;
    }
    locked(world, team, lock.hit)
}

pub(super) fn locked(world: &DynamicWorld, team: u8, hit: ProjectileHit) -> Option<Target> {
    match hit {
        ProjectileHit::Unit(id) => world
            .enemies
            .get(&id)
            .filter(|u| u.team != team && u.health > 0.0)
            .map(|u| Target::unit(&u)),
        ProjectileHit::Player(id) => super::avatar::body(world, id)
            .filter(|u| u.team != team)
            .as_ref()
            .map(Target::unit),
        _ => structure(world, hit)
            .filter(|s| s.team != team)
            .map(|s| s.target()),
    }
}

/// Both standard and tractor turrets prioritize the unit type before the
/// individual weapon's distance or cost. Avatars are stored separately.
pub(super) fn enemy_unit(
    world: &DynamicWorld,
    team: u8,
    air: bool,
    ground: bool,
    cost: impl FnMut(&EnemyUnit, &crate::game::unit_types::UnitStats, Target) -> Option<f32>,
) -> Option<ProjectileHit> {
    best_unit(world, team, air, |t| t.matches(air, ground), cost)
}

/// TurretBuild searches for grounded and non-grounded bodies. A tractor
/// beam or an individual projectile still applies Unit.checkTarget.
pub(super) fn turret_unit(
    world: &DynamicWorld,
    team: u8,
    air: bool,
    ground: bool,
    cost: impl FnMut(&EnemyUnit, &crate::game::unit_types::UnitStats, Target) -> Option<f32>,
) -> Option<ProjectileHit> {
    best_unit(
        world,
        team,
        air,
        |t| {
            if crate::network::units::unit_is_grounded(t.elevation) {
                ground
            } else {
                air
            }
        },
        cost,
    )
}

fn best_unit(
    world: &DynamicWorld,
    team: u8,
    air: bool,
    accepts: impl Fn(Target) -> bool,
    mut cost: impl FnMut(&EnemyUnit, &crate::game::unit_types::UnitStats, Target) -> Option<f32>,
) -> Option<ProjectileHit> {
    use crate::game::unit_types::{unit_stats, unit_target_priority};
    if team == 0 {
        return None;
    }
    let fog = {
        let rules = world.wave_rules.read();
        rules.fog && !rules.is_ai_team(team)
    };
    let mut best: Option<(f32, f32, i32, ProjectileHit)> = None;
    let mut consider = |u: &EnemyUnit, hit: ProjectileHit| {
        if u.team == team || u.team == 0 || u.health <= 0.0 {
            return;
        }
        let Some(body) = unit_stats(u.unit_type) else {
            return;
        };
        if !(body.targetable || body.vulnerable_with_payloads && !u.payloads.is_empty()) {
            return;
        }
        let target = Target::unit(u);
        if !accepts(target) {
            return;
        }
        let Some(score) = cost(u, body, target) else {
            return;
        };
        if fog && !visible(world, team, target) {
            return;
        }
        let priority = unit_target_priority(u.unit_type);
        if best.is_none_or(|(prev, old, id, _)| {
            priority > prev || (priority == prev && (score, u.id) < (old, id))
        }) {
            best = Some((priority, score, u.id, hit));
        }
    };
    for u in world.enemies.iter() {
        consider(&u, ProjectileHit::Unit(u.id));
    }
    if air {
        let players: Vec<_> = world
            .players
            .iter()
            .filter(|p| !p.dead && p.team != team)
            .map(|p| p.unit_id)
            .collect();
        for id in players {
            if let Some(u) = super::avatar::body(world, id) {
                consider(&u, ProjectileHit::Player(id));
            }
        }
    }
    best.map(|v| v.3)
}

fn visible(world: &DynamicWorld, team: u8, target: Target) -> bool {
    world
        .strategy
        .fog
        .read()
        .sees_unit(team, target.point.0, target.point.1, target.radius * 2.)
}

pub(super) fn find_building(
    world: &DynamicWorld,
    team: u8,
    at: Point,
    range: f32,
    friend: bool,
    under: bool,
) -> Option<Structure> {
    building_matching(world, team, at, range, friend, |s| {
        friend || under || !block_under_bullets(s.block)
    })
}

pub(super) fn building_matching(
    world: &DynamicWorld,
    team: u8,
    at: Point,
    range: f32,
    friend: bool,
    eligible: impl Fn(Structure) -> bool,
) -> Option<Structure> {
    let capture = !friend && world.wave_rules.read().core_capture;
    let mut best: Option<(f32, f32, Structure)> = None;
    let consider = |s: Structure| {
        if (s.team == 0 && !capture)
            || (s.team == team) != friend
            || s.health <= 0.0
            || s.block <= 0
        {
            return;
        }
        let b = block_stats(s.block);
        if !b.targetable || (friend && s.health >= s.max_health - 0.0001) || !eligible(s) {
            return;
        }
        let t = s.target();
        let d = (t.point.0 - at.0).hypot(t.point.1 - at.1) - t.radius;
        let priority = if friend { 0.0 } else { b.target_priority };
        if d < range
            && (friend || crate::network::fog::discovered(world, team, s.pos, b.size))
            && best.is_none_or(|(p, old, v)| {
                priority > p || (priority == p && (d, s.pos) < (old, v.pos))
            })
        {
            best = Some((priority, d, s));
        }
    };
    visit_structures(world, consider);
    best.map(|(_, _, s)| s)
}

/// Visit every root building once, including static buildings and all cores.
/// The callback must not look up another tile while a map guard is held.
pub(super) fn visit_structures(world: &DynamicWorld, mut consider: impl FnMut(Structure)) {
    let mut seen = std::collections::HashSet::new();
    for t in world.tiles.iter() {
        seen.insert(t.position);
        if !is_core_block(t.block) {
            consider(Structure::from_tile(
                t.position,
                t.team,
                t.block,
                dynamic_tile_health(&t),
            ));
        }
    }
    for t in world.base_buildings.iter() {
        if !is_core_block(t.block) && !seen.contains(&t.position) {
            consider(Structure::from_tile(t.position, t.team, t.block, t.health));
        }
    }
    visit_cores(world, consider);
}

/// A ray through any occupied tile resolves to the owning building.
pub(super) fn at_tile(world: &DynamicWorld, pos: i32) -> Option<Structure> {
    use crate::network::buildings::construction::{base_origin, dynamic_at};
    super::navigation_index(world, pos >> 16, i32::from(pos as i16))?;
    if let Some(t) = dynamic_at(world, pos) {
        if !is_core_block(t.block) {
            return (t.block > 0).then(|| {
                Structure::from_tile(t.position, t.team, t.block, dynamic_tile_health(&t))
            });
        }
    }
    let origin = base_origin(world, pos);
    if let Some(t) = world.base_buildings.get(&origin) {
        if !is_core_block(t.block) {
            return Some(Structure::from_tile(t.position, t.team, t.block, t.health));
        }
    }
    let mut found = None;
    visit_cores(world, |core| {
        let t = core.target();
        if (t.point.0 - f32::from((pos >> 16) as i16) * 8.0).abs() < t.radius
            && (t.point.1 - f32::from(pos as i16) * 8.0).abs() < t.radius
        {
            found = Some(core);
        }
    });
    found
}
