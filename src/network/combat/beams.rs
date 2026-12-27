//! Instant lines resolve at launch. Sustained beams repeat the same query at
//! each damage interval with the current muzzle, angle and fading length.
mod geometry;
use super::contact::BuildingContact;
use super::damage::damage_projectile_target;
use super::projectiles::projectile_impact_effects;
use crate::compat_target::SimulationVersion;
use crate::game::bullet_catalog::BulletStats;
use crate::game::{arc_cos, arc_sin, offset_degrees};
use crate::network::outbound::FrameEmit;
use crate::network::world::{DynamicWorld, Projectile};
use geometry::{Contact, Ray};

type Point = (f32, f32);

fn distance(a: Point, b: Point) -> f32 {
    let (x, y) = (a.0 - b.0, a.1 - b.1);
    (x * x + y * y).sqrt()
}

fn rail_stop(version: SimulationVersion, start: Point, at: Point, angle: f32) -> f32 {
    if version == SimulationVersion::Previous {
        return distance(start, at);
    }
    let theta = (-angle).to_radians();
    let depth = ((at.0 - start.0) * arc_cos(theta) - (at.1 - start.1) * arc_sin(theta)).max(0.0);
    let (x, y) = offset_degrees(angle, depth);
    distance(start, (start.0 + x, start.1 + y))
}

fn hit(world: &DynamicWorld, out: &dyn FrameEmit, p: &mut Projectile, c: Contact) -> bool {
    let (x, y) = c.point;
    if let Some(b) = c.building {
        if b.team == p.team {
            if p.heals && c.health < b.max && !(5..=20).contains(&b.block) {
                damage_projectile_target(world, out, c.target, p);
                if world.game_state.simulation_version == SimulationVersion::Previous {
                    // 160.5 invokes hit(b) even for an indirect heal.
                    let muzzle = p.segment(0.0).0;
                    projectile_impact_effects(world, out, p, muzzle.0, muzzle.1);
                }
            }
            return false;
        }
        damage_projectile_target(world, out, c.target, p);
        BuildingContact {
            block: b.block,
            pos: b.pos,
            team: b.team,
            point: c.point,
        }
        .react(world, out, p);
        projectile_impact_effects(world, out, p, x, y);
    } else {
        projectile_impact_effects(world, out, p, x, y);
        p.collided.push(c.target);
        damage_projectile_target(world, out, c.target, p);
    }
    true
}

fn siphon(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    p: &mut Projectile,
    stats: &BulletStats,
    ray: &Ray<'_>,
) {
    let Some(c) = ray.sap(p, (p.target_x, p.target_y)) else {
        return;
    };
    let heal = c.health.min(stats.damage).max(0.0) * stats.sap_strength;
    if let Some(mut owner) = world.enemies.get_mut(&p.shooter_id) {
        owner.health = (owner.health + heal).min(super::enemy_max_health(&owner));
    }
    (p.target_x, p.target_y) = c.center;
    hit(world, out, p, c);
}

fn trace(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    p: &mut Projectile,
    stats: &BulletStats,
    angle: f32,
    length: f32,
) {
    let Some(m) = p.motion else {
        return;
    };
    let start = (m.x, m.y);
    let ray = Ray::new(world, p, start, angle, length);
    if stats.sap_length > 0.0 {
        siphon(world, out, p, stats, &ray);
        return;
    }
    let laser = stats.laser_length > 0.0 || stats.shrapnel_length > 0.0;
    let cutoff = if laser {
        ray.reach(p, stats, length, true)
    } else {
        length
    };
    let reach = ray.reach(p, stats, cutoff, false);
    let mut reported = if laser { cutoff } else { reach };
    let mut count = 0;
    for c in ray.contacts(p, stats, reach) {
        if p.damage <= 0.0 || (stats.pierce_cap > 0 && count >= stats.pierce_cap) {
            break;
        }
        if !hit(world, out, p, c) {
            continue;
        }
        count += 1;
        if stats.rail_length > 0.0 {
            let cost = (c.health + c.shield.max(0.0)) * stats.pierce_damage_factor;
            p.damage = (p.damage - cost.max(0.0)).max(0.0);
            if p.damage <= 0.0 {
                let at = if c.building.is_some() {
                    c.point
                } else {
                    c.center
                };
                reported = reported.min(rail_stop(
                    world.game_state.simulation_version,
                    start,
                    at,
                    angle,
                ));
            }
        }
    }
    if let Some(m) = p.motion.as_mut() {
        m.beam_length = reported;
    }
    let (dx, dy) = offset_degrees(angle, reported);
    (p.target_x, p.target_y) = (start.0 + dx, start.1 + dy);
}

pub(super) fn fire(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    id: i32,
    stats: &BulletStats,
    angle: f32,
) {
    let length = stats
        .laser_length
        .max(stats.rail_length)
        .max(stats.shrapnel_length)
        .max(stats.sap_length + stats.sap_random);
    if length <= 0.0 {
        return;
    }
    let Some(mut p) = world.projectiles.get(&id).map(|v| v.clone()) else {
        return;
    };
    trace(world, out, &mut p, stats, angle, length);
    if stats.lightning_spacing > 0.0 {
        let at = (p.source_x, p.source_y);
        let limit = p.motion.map_or(length, |m| m.beam_length);
        super::lightning::laser_arcs(world, id, stats, p.bullet_id, at, angle, limit);
    }
    if let Some(mut record) = world.projectiles.get_mut(&id) {
        *record = p;
    }
}

pub(super) fn pulse(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    p: &mut Projectile,
    stats: &BulletStats,
) -> bool {
    let Some(m) = p.motion.as_mut() else {
        return false;
    };
    let now = *world.game_state.simulation_time.read();
    let pulse = m.elapsed(
        usize::from(stats.continuous_length > 0.),
        now,
        stats.continuous_interval,
    );
    if stats.point_effect_interval > 0. {
        m.elapsed(1, now, stats.point_effect_interval);
    }
    if !pulse {
        return false;
    }
    let m = *m;
    if stats.continuous_length == 0.0 {
        let point = Ray::new(world, p, (p.aim_x, p.aim_y), 0.0, 0.0);
        let mut changed = false;
        for c in point.point(p) {
            changed |= hit(world, out, p, c);
        }
        return changed;
    }
    let scale = if stats.beam_slope {
        1.0 - (m.age / p.total_ticks * 2.0 - 1.0).abs()
    } else if stats.beam_fade > 0.0 && m.age > p.total_ticks - stats.beam_fade {
        (1.0 - (m.age - (stats.lifetime - stats.beam_fade)) / stats.beam_fade).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let initial = p.damage;
    if stats.beam_timescale {
        if let Some(pos) = p.source_position {
            p.damage *= crate::network::economy::building_time_scale(world, pos);
        }
    }
    trace(
        world,
        out,
        p,
        stats,
        m.heading().0,
        stats.continuous_length * scale,
    );
    p.damage = initial;
    true
}
