//! Selection is centered on the shot's original aim, which can differ
//! substantially from the current position of a slowly turning missile.
use super::flight_index::FlightIndex;
use crate::compat_target::SimulationVersion;
use crate::game::content::{block_stats, unit_movement};
use crate::network::world::{DynamicWorld, Projectile, ProjectileHit};

type Point = (f32, f32);

#[derive(Default)]
struct Candidate(Option<(f32, f32, Point)>);

impl Candidate {
    fn consider(&mut self, priority: f32, distance: f32, point: Point) {
        if self
            .0
            .is_none_or(|(p, d, _)| priority > p || (priority == p && distance < d))
        {
            self.0 = Some((priority, distance, point));
        }
    }
}

fn aimed_building(world: &DynamicWorld, view: &FlightIndex, p: &Projectile) -> Option<Point> {
    if !p.collides_ground
        || (p.heals && world.game_state.simulation_version == SimulationVersion::Previous)
    {
        return None;
    }
    let pos = p.enemy_target_position.or_else(|| {
        (p.aim_x != -1. || p.aim_y != -1.).then(|| {
            let x = super::enemy::world_to_tile(p.aim_x);
            let y = super::enemy::world_to_tile(p.aim_y);
            (x << 16) | (y & 0xffff)
        })
    })?;
    let x = (pos >> 16) as f32 * 8.;
    let y = pos as i16 as f32 * 8.;
    let mut aimed = None;
    view.visit_buildings_in_rect(
        world,
        [x - 0.5, y - 0.5, 1., 1.],
        |team| team != p.team,
        |e| {
            if !p.collided.contains(&e.value.id()) {
                aimed = Some((e.x, e.y));
            }
        },
    );
    aimed
}

pub(super) fn aim(
    world: &DynamicWorld,
    view: &FlightIndex,
    p: &Projectile,
    delta: f32,
) -> Option<Point> {
    if p.homing_range <= 0.0
        || p.homing_power <= 0.0001
        || p.damage_interval.is_some()
        || p.motion
            .map_or(p.total_ticks - p.remaining_ticks, |m| m.age)
            < p.homing_delay
    {
        return None;
    }
    if let Some(at) = aimed_building(world, view, p) {
        return Some(at);
    }
    if p.team == 0 && !p.heals {
        return None;
    }
    let at = if p.motion.is_some() {
        p.segment(delta).1
    } else {
        p.segment(0.).0
    };
    let x = if p.aim_x >= 0. { p.aim_x } else { at.0 };
    let y = if p.aim_y >= 0. { p.aim_y } else { at.1 };
    let range = p.homing_range;
    let bounds = [x - range, y - range, 2. * range, 2. * range];
    let mut best = Candidate::default();
    // A healing projectile uses an unfiltered viewer but still excludes
    // its own units. A direct building aim already won above, even in fog.
    let (fog, capture, limited) = {
        let r = world.wave_rules.read();
        (
            !p.heals && crate::network::fog::applies(&r, p.team),
            r.core_capture,
            r.limit_map_area,
        )
    };
    view.units(world)
        .nearby_enemies(p.team, bounds, |id, point, elevation| {
            if !crate::network::units::unit_check_target(
                elevation,
                p.collides_air,
                p.collides_ground,
            ) {
                return;
            }
            let (hit, kind, loaded) = if let Some(u) = world.enemies.get(&id) {
                if u.team == 0 || u.health <= 0. {
                    return;
                }
                (ProjectileHit::Unit(id), u.unit_type, !u.payloads.is_empty())
            } else if let Some(u) = world.players.get(&id) {
                if u.dead || u.team == 0 {
                    return;
                }
                (
                    ProjectileHit::Player(id),
                    super::avatar::core_ship_type(world, &u),
                    !u.payloads.is_empty(),
                )
            } else {
                return;
            };
            if p.collided.contains(&hit) || !super::avatar::targetable(kind, loaded) {
                return;
            }
            let size = unit_movement(kind).hit_size;
            let dx = point.0 - x;
            let dy = point.1 - y;
            let distance = dx * dx + dy * dy - size * size;
            if distance < range * range
                && (!fog
                    || world
                        .strategy
                        .fog
                        .read()
                        .sees_unit(p.team, point.0, point.1, size))
            {
                best.consider(
                    crate::game::unit_types::unit_target_priority(kind),
                    distance,
                    point,
                );
            }
        });
    if best.0.is_some() || !p.collides_ground {
        return best.0.map(|v| v.2);
    }
    view.visit_buildings_in_rect(
        world,
        bounds,
        |side| (side != 0 || capture) && (side != p.team || p.heals),
        |e| {
            let b = e.value;
            let stats = block_stats(b.block);
            if p.collided.contains(&b.id())
                || (if b.team == p.team {
                    b.health >= b.max_health - 0.001
                } else {
                    !stats.targetable
                })
            {
                return;
            }
            let distance = (e.x - x).hypot(e.y - y) - e.size * 0.5;
            if distance >= range {
                return;
            }
            if p.heals {
                if limited
                    && crate::network::buildings::construction::sites::dark(
                        world,
                        &world.wave_rules.read(),
                        b.pos,
                    )
                {
                    return;
                }
            } else if !crate::network::fog::discovered(world, p.team, b.pos, stats.size) {
                return;
            }
            best.consider(stats.target_priority, distance, (e.x, e.y));
        },
    );
    best.0.map(|v| v.2)
}

#[cfg(test)]
mod tests;
