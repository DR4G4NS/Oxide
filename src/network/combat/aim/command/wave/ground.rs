//! GroundAI, HugAI and SuicideAI share a core field but differ in how
//! they leave that field, what blocks an approach and when they stop.
use super::*;
use crate::{
    game::content::block_placement,
    network::{
        buildings::power::raycast_tiles,
        combat::{
            collision_position_passable,
            enemy::{enemy_goals_field, navigation_index, world_to_tile, NavigationClass},
            unit_combat::unit_collision_layer,
        },
        units::mining::{choose_flow_step, navigation_tile_avoided},
    },
};

#[cfg(test)]
mod tests;

impl Lanes {
    fn field(&self, u: &EnemyUnit) -> Option<&crate::network::combat::enemy::NavigationGrid> {
        let class = NavigationClass::for_unit(u.unit_type);
        self.fields
            .iter()
            .find(|(team, c, _)| *team == u.team && *c == class)
            .map(|(_, _, f)| f.as_ref())
    }
    /// Each class uses one completed field for the current movement pass.
    /// A wall can disappear under the treads after the field was sampled.
    pub(super) fn prepare(&mut self, world: &DynamicWorld, u: &EnemyUnit) {
        if self.field(u).is_some() {
            return;
        }
        let class = NavigationClass::for_unit(u.unit_type);
        let goals = self.goals(world, u.team, class);
        if goals.is_empty() {
            return;
        }
        self.fields.push((
            u.team,
            class,
            enemy_goals_field(world, class, u.team, goals),
        ));
    }
    fn goals(&self, world: &DynamicWorld, team: u8, class: NavigationClass) -> Vec<usize> {
        let mut goals: Vec<_> = self
            .cores
            .iter()
            .filter(|c| c.team != team && (c.team != 0 || self.capture))
            .filter_map(|c| navigation_index(world, c.pos >> 16, c.pos as i16 as i32))
            .collect();
        if self.random && self.wave_team == team {
            fields::extend(self, world, team, class, &mut goals);
        }
        if self.waves && self.default_team == team {
            goals.extend(
                self.spawns.iter().filter_map(|p| {
                    navigation_index(world, world_to_tile(p.0), world_to_tile(p.1))
                }),
            );
        }
        goals
    }
}

fn path(world: &DynamicWorld, lanes: &Lanes, u: &mut EnemyUnit, avoid: bool, dt: f32) {
    let Some(start) = navigation_index(world, world_to_tile(u.x), world_to_tile(u.y)) else {
        return;
    };
    let Some(field) = lanes.field(u) else {
        return;
    };
    let avoid = avoid && unit_collision_layer(u) == 0;
    let Some(next) = choose_flow_step(field, world.width, world.height, start, |i| {
        !avoid
            || !navigation_tile_avoided(
                &lanes.avoidance,
                u.id,
                i as i32 % world.width,
                i as i32 / world.width,
            )
    }) else {
        return;
    };
    let (x, y) = (
        (next as i32 % world.width) as f32 * 8.,
        (next as i32 / world.width) as f32 * 8.,
    );
    if collision_position_passable(world, u, x, y) {
        let angle = arc_angle(x - u.x, y - u.y).to_radians();
        let speed = terrain_speed(world, u);
        steering::apply(
            world,
            u,
            (arc_cos(angle) * speed, arc_sin(angle) * speed),
            dt,
        );
    }
}

fn stuck_threshold(s: &UnitStats) -> f32 {
    (24. / s.speed).max(1.)
}

/// On the transition into a jam, nearby ground units use avoidance as
/// well. Snapshot before acquiring any controller state for another unit.
fn notify(world: &DynamicWorld, u: &EnemyUnit) {
    let radius = u.hit_size() * 0.6 * 2.;
    let nearby: Vec<_> = world
        .enemies
        .iter()
        .filter_map(|other| {
            let s = unit_stats(other.unit_type)?;
            let hit = other.hit_size();
            let valid = other.id != u.id
                && other.team == u.team
                && matches!(s.wave_ai, WaveAI::Ground | WaveAI::Suicide)
                && matches!(
                    other.authority,
                    crate::network::world::UnitAuthority::DefaultAi
                )
                && within(u.x, u.y, other.x, other.y, radius + hit * 0.5);
            valid.then_some((
                other.id,
                other.unit_type,
                other.x,
                other.y,
                stuck_threshold(s),
            ))
        })
        .collect();
    for (id, kind, x, y, threshold) in nearby {
        let mut w = world
            .game_state
            .extras
            .weapons
            .entry(id)
            .or_insert_with(|| Armament::new(kind));
        w.guidance.stuck = threshold + 1.;
        w.guidance.anchor = Some((x, y));
    }
}

fn obstructed(world: &DynamicWorld, u: &EnemyUnit, t: Sight, suicide: bool) -> (bool, bool) {
    let tile = |(x, y): Point| (world_to_tile(x) << 16) | (world_to_tile(y) as u16 as i32);
    let mut enemy = false;
    let blocked = raycast_tiles(tile((u.x, u.y)), tile(t.target.point), |p| {
        let (x, y) = (p >> 16, p as i16 as i32);
        let mut check = |x: i32, y: i32| {
            if navigation_index(world, x, y).is_none() {
                return true;
            }
            if suicide {
                if let Some(b) = targeting::at_tile(world, (x << 16) | y) {
                    if b.id() == t.lock.hit {
                        return false;
                    }
                    if b.team != u.team {
                        enemy = true;
                        return true;
                    }
                }
            }
            !collision_position_passable(world, u, x as f32 * 8., y as f32 * 8.)
        };
        if suicide {
            // SuicideAI returns from the first iteration of the d4 loop,
            // even when that first (east) neighbour is passable.
            check(x + 1, y)
        } else {
            check(x + 1, y) || check(x, y + 1) || check(x - 1, y) || check(x, y - 1) || check(x, y)
        }
    });
    (blocked, enemy)
}

fn close_in(world: &DynamicWorld, u: &mut EnemyUnit, t: Target, circle: bool, dt: f32) {
    let v = (t.point.0 - u.x, t.point.1 - u.y);
    let speed = terrain_speed(world, u);
    let vec = if circle && v.0 * v.0 + v.1 * v.1 < (u.hit_size() * 0.5 + t.radius).powi(2) {
        steering::scale((-v.1, v.0), speed)
    } else if v.0 * v.0 + v.1 * v.1 > speed * speed {
        steering::scale(v, speed)
    } else {
        v
    };
    steering::apply(world, u, vec, dt);
}

pub(super) fn advance(
    search: &Search<'_>,
    lanes: &Lanes,
    u: &mut EnemyUnit,
    s: &UnitStats,
    main: Option<Sight>,
    g: &mut WaveGuidance,
) -> Option<Sight> {
    let (world, dt) = (search.world, search.dt);
    let hug = s.wave_ai == WaveAI::Hug;
    let core = lanes.core(u, false);
    let forced = core.filter(|t| {
        t.target
            .within((u.x, u.y), s.max_range / if hug { 1.1 } else { 1.3 })
    });
    let target = forced.or(main);
    let spawner = if lanes.waves { lanes.spawn(u) } else { None };
    let excluded = u.team == lanes.default_team
        && spawner.is_some_and(|p| within(u.x, u.y, p.0, p.1, lanes.exclusion + 120.));
    let threshold = stuck_threshold(s);
    let stop =
        core.is_some_and(|t| distance2((u.x, u.y), t.target.point) < (s.range * 0.5).powi(2));
    if hug {
        if let Some(t) = target.filter(|t| {
            distance2((u.x, u.y), t.target.point) < s.range * s.range
                && !obstructed(world, u, *t, false).0
        }) {
            close_in(world, u, t.target, true, dt);
        } else if !excluded {
            path(world, lanes, u, false, dt);
        }
    } else if !stop && !excluded && (core.is_some() || spawner.is_some()) {
        path(world, lanes, u, g.stuck >= threshold, dt);
        if g.anchor.is_some_and(|p| within(u.x, u.y, p.0, p.1, 12.)) {
            let before = g.stuck;
            g.stuck += dt;
            if before < threshold && g.stuck >= threshold {
                notify(world, u);
            }
        } else {
            g.stuck = 0.;
            g.anchor = Some((u.x, u.y));
        }
    } else {
        g.stuck = 0.;
    }
    if s.can_boost && u.elevation > 0.001 && !crate::network::units::terrain::solid_under(world, u)
    {
        u.elevation = (u.elevation - s.descent_speed * dt).max(0.);
    }
    face(world, search.unit, u, target, dt);
    forced
}

pub(super) fn suicide(
    search: &Search<'_>,
    lanes: &Lanes,
    u: &mut EnemyUnit,
    s: &UnitStats,
    tracking: &mut Tracking,
    now: f32,
) -> Command {
    let world = search.world;
    let at = (u.x, u.y);
    let core = lanes.core(u, false);
    let mut selected = search.recall(tracking.main);
    if due(&mut tracking.scan_time, now, selected.is_some()) {
        selected = search
            .choose_unit(at, s.max_range, s.target_air, s.target_ground)
            .or_else(|| {
                targeting::building_matching(world, u.team, at, s.max_range, false, |b| {
                    s.target_ground && !block_stats(b.block).conveyor_or_conduit
                })
                .map(|b| b.id())
            })
            .and_then(|hit| Sight::new(world, u.team, hit, search.dt));
    }
    let target = selected.or(core);
    tracking.main = target.map(|t| t.lock);
    let mut direct = false;
    let mut fire = false;
    let close = target.filter(|t| t.target.within(at, s.max_range));
    if let Some(t) = close {
        fire = weapon_mounts(u.unit_type)
            .first()
            .is_some_and(|w| t.target.within(at, w.range));
        let stay = matches!(t.lock.hit, ProjectileHit::Building(_))
            && targeting::structure(world, t.lock.hit)
                .is_some_and(|b| matches!(block_placement(b.block).group, 1 | 4 | 6));
        if !stay {
            let (blocked, enemy) = obstructed(world, u, t, true);
            fire |= enemy;
            if !blocked {
                direct = true;
                close_in(world, u, t.target, false, search.dt);
            }
        }
    }
    if !direct
        && !(core.is_none()
            && lanes.waves
            && lanes.default_team == u.team
            && lanes
                .spawn(u)
                .is_some_and(|p| within(u.x, u.y, p.0, p.1, lanes.exclusion + 120.)))
    {
        path(world, lanes, u, false, search.dt);
    }
    face(world, search.unit, u, target, search.dt);
    Command {
        rotate: close.is_some(),
        shoot: fire,
        ..Command::default()
    }
}
