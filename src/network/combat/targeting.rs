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

/// A friendly or temporarily untargetable object still exists. A destroyed
/// object resets the controller's search timer even if a new building
/// occupies the same cell.
pub(super) fn lock_present(world: &DynamicWorld, lock: Lock) -> bool {
    lock_on(world, lock.hit).generation == lock.generation
        && registered_target(world, lock.hit).is_some()
}

pub(super) fn registered_target(world: &DynamicWorld, hit: ProjectileHit) -> Option<Target> {
    locked_if(world, None, hit, |_| true)
}

/// Command, missile and autonomous weapon locks retain a building
/// instance. A later occupier of its tile is a different target.
pub(super) fn attack_lock(world: &DynamicWorld, team: u8, lock: Lock) -> Option<Target> {
    if lock_on(world, lock.hit).generation != lock.generation {
        return None;
    }
    attack_target(world, team, lock.hit)
}

/// Check cargo on every weapon update. A carrier can pick up or release
/// its payload between scans. This also applies to player-controlled ships.
pub(super) fn attack_target(world: &DynamicWorld, team: u8, hit: ProjectileHit) -> Option<Target> {
    locked_if(world, Some(team), hit, |u| {
        super::avatar::targetable(u.unit_type, !u.payloads.is_empty())
    })
}

pub(super) fn locked(world: &DynamicWorld, team: u8, hit: ProjectileHit) -> Option<Target> {
    locked_if(world, Some(team), hit, |_| true)
}

fn locked_if(
    world: &DynamicWorld,
    exclude: Option<u8>,
    hit: ProjectileHit,
    accept: impl Fn(&EnemyUnit) -> bool,
) -> Option<Target> {
    match hit {
        ProjectileHit::Unit(id) => world
            .enemies
            .get(&id)
            .filter(|u| Some(u.team) != exclude && u.health > 0.0 && accept(u))
            .map(|u| Target::unit(&u))
            .or_else(|| {
                world
                    .restored_flight_target(id)
                    .filter(|u| Some(u.team) != exclude && accept(u))
                    .as_ref()
                    .map(Target::unit)
            }),
        ProjectileHit::Player(id) => super::avatar::body(world, id)
            .filter(|u| Some(u.team) != exclude && accept(u))
            .as_ref()
            .map(Target::unit),
        _ => structure(world, hit)
            .filter(|s| Some(s.team) != exclude)
            .map(|s| s.target()),
    }
}

/// ClosestEnemy and turret scans stop at the first equally ranked
/// candidate. Walk the spatial index only on a tie, after all map
/// guards are released. Most searches need just the single winner.
pub(super) struct Choice<T> {
    leader: Option<(f32, f32, i32, T)>,
    equal: std::collections::BTreeMap<i32, T>,
}

impl<T: Copy> Choice<T> {
    pub(super) fn new() -> Self {
        Self {
            leader: None,
            equal: Default::default(),
        }
    }

    pub(super) fn offer(&mut self, priority: f32, cost: f32, key: i32, entry: T) {
        if let Some((old, score, first, candidate)) = self.leader {
            if priority == old && cost == score {
                self.equal.insert(first, candidate);
                self.equal.insert(key, entry);
                return;
            }
            if !(priority > old || priority == old && cost < score) {
                return;
            }
            self.equal.clear();
        }
        self.leader = Some((priority, cost, key, entry));
    }

    pub(super) fn finish_buildings(
        self,
        world: &DynamicWorld,
        view: &super::flight_index::FlightIndex,
        area: [f32; 4],
        allow: impl Fn(u8) -> bool,
    ) -> Option<T> {
        self.finish(|visit| {
            if let Some(sites) = world.strategy.target_sites.read().as_ref() {
                sites.visit_rect(area, allow, visit);
                return;
            }
            view.visit_buildings_in_rect(world, area, allow, |s| visit(s.value.pos));
        })
    }

    fn finish(self, visit: impl FnOnce(&mut dyn FnMut(i32))) -> Option<T> {
        let (_, _, _, first) = self.leader?;
        if self.equal.is_empty() {
            return Some(first);
        }
        let mut result = None;
        visit(&mut |key| {
            if result.is_none() {
                result = self.equal.get(&key).copied();
            }
        });
        // Entries outside the world bounds are not indexed. Fall back
        // deterministically for detached worlds without a valid tree.
        result.or_else(|| self.equal.first_key_value().map(|(_, v)| *v))
    }
}

pub(super) fn closest_unit(
    world: &DynamicWorld,
    team: u8,
    at: Point,
    range: f32,
    air: bool,
    ground: bool,
) -> Option<ProjectileHit> {
    nearby_unit(world, team, at, range, air, |t| t.matches(air, ground))
}

/// Flight and team decide acquisition. Once a target is underneath the
/// bomber, a change of allegiance or elevation alone does not release it.
pub(super) fn bomber_target(
    world: &DynamicWorld,
    unit: &EnemyUnit,
    cached: &mut Option<Lock>,
) -> bool {
    let at = (unit.x, unit.y);
    let size = unit.hit_size();
    if cached.is_some_and(|lock| {
        lock_on(world, lock.hit).generation == lock.generation
            && registered_target(world, lock.hit).is_some_and(|t| t.within(at, size * 0.5))
    }) {
        return true;
    }
    *cached = nearby_unit(world, unit.team, at, size, false, |t| !t.flying())
        .or_else(|| find_building(world, unit.team, at, size, false, true).map(Structure::id))
        .map(|hit| lock_on(world, hit));
    cached.is_some()
}

fn nearby_unit(
    world: &DynamicWorld,
    team: u8,
    at: Point,
    range: f32,
    air: bool,
    accepts: impl Fn(Target) -> bool,
) -> Option<ProjectileHit> {
    best_unit(world, team, air, accepts, |_, _, t| {
        let (dx, dy) = (t.point.0 - at.0, t.point.1 - at.1);
        let d = dx * dx + dy * dy - (t.radius * 2.).powi(2);
        (d < range * range && dx.abs() < range + t.radius && dy.abs() < range + t.radius)
            .then_some(d)
    })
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
    let mut best = Choice::new();
    let mut consider = |u: &EnemyUnit, hit: ProjectileHit| {
        if u.team == team || u.team == 0 {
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
        best.offer(priority, score, u.id, hit);
    };
    for u in world.enemies.iter() {
        if u.health > 0. {
            consider(&u, ProjectileHit::Unit(u.id));
        }
    }
    for u in world.restored_flight_targets() {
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
    best.finish(|visit| {
        // The caller already applied the weapon's range and target mask.
        let bounds = [
            -250.,
            -250.,
            world.width as f32 * 8. + 500.,
            world.height as f32 * 8. + 500.,
        ];
        super::sweep::Frame::new(world).nearby_enemies(team, bounds, |id, _, _| visit(id));
    })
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
    let mut best = Choice::new();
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
        if d < range && (friend || crate::network::fog::discovered(world, team, s.pos, b.size)) {
            best.offer(priority, d, s.pos, s);
        }
    };
    visit_in_range(
        world,
        at,
        range,
        |side| (side != 0 || capture) && (side == team) == friend,
        consider,
    );
    best.finish_buildings(
        world,
        &super::flight_index::FlightIndex::default(),
        [at.0 - range, at.1 - range, range * 2., range * 2.],
        |side| (side == team) == friend,
    )
}

/// The registered quadtree keeps building origins in sync with placement,
/// capture and removal. Only use it to narrow the candidates. Read health
/// and ownership from the current world after dropping the index guard.
fn visit_in_range(
    world: &DynamicWorld,
    at: Point,
    range: f32,
    allow: impl Fn(u8) -> bool,
    mut consider: impl FnMut(Structure),
) {
    // Leave a margin for rounding near an edge of a multiblock. The exact
    // distance, eligibility and original tie rectangle are checked separately.
    let extent = range + 1.;
    let positions = if range.is_finite() && range >= 0. {
        world.strategy.target_sites.read().as_ref().map(|sites| {
            let mut positions = Vec::new();
            sites.visit_rect(
                [at.0 - extent, at.1 - extent, 2. * extent, 2. * extent],
                allow,
                |pos| positions.push(pos),
            );
            positions
        })
    } else {
        None
    };
    let Some(positions) = positions else {
        return visit_structures(world, consider);
    };
    for pos in positions {
        if let Some(s) = structure(world, ProjectileHit::Building(pos)) {
            if !is_core_block(s.block) {
                consider(s);
            }
        }
    }
    // Core health belongs to the team registry, including legacy spawns.
    visit_cores(world, consider);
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

#[cfg(test)]
mod tests;
