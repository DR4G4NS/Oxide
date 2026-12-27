//! Selection is centered on the shot's original aim, which can differ
//! substantially from the current position of a slowly turning missile.
use crate::compat_target::SimulationVersion;
use crate::game::content::{block_health, block_stats, unit_movement};
use crate::game::unit_types::unit_stats;
use crate::network::buildings::construction::{building_world_center, dynamic_at};

use crate::network::world::{possessed_unit_id, DynamicWorld, Projectile, ProjectileHit};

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

fn aimed_building(world: &DynamicWorld, p: &Projectile) -> Option<Point> {
    if !p.collides_ground
        || (p.heals && world.game_state.simulation_version == SimulationVersion::Previous)
    {
        return None;
    }
    let pos = p.enemy_target_position.or_else(|| {
        (p.aim_x >= 0.0 && p.aim_y >= 0.0).then(|| {
            let x = (p.aim_x / 8.0).round() as i32;
            let y = (p.aim_y / 8.0).round() as i32;
            (x << 16) | (y & 0xffff)
        })
    })?;
    let (center, team, block) = dynamic_at(world, pos)
        .map(|b| (b.position, b.team, b.block))
        .or_else(|| {
            world
                .base_buildings
                .get(&pos)
                .map(|b| (b.position, b.team, b.block))
        })
        .or_else(|| {
            let team = crate::network::world::core_team_at_position(world, pos).or_else(|| {
                (pos == world.core_position && *world.game_state.core_health.read() > 0.0)
                    .then_some(1)
            })?;
            let block = crate::network::world::team_core_snapshot(world, team)
                .into_iter()
                .find(|c| c.position == pos)
                .map_or(339, |b| b.block);
            Some((pos, team, block))
        })?;
    (block != 0 && team != p.team && !p.collided.contains(&ProjectileHit::Building(center)))
        .then(|| building_world_center(center, block))
}

pub(super) fn aim(world: &DynamicWorld, p: &Projectile, delta: f32) -> Option<Point> {
    if p.homing_range <= 0.0
        || p.homing_power <= 0.0001
        || p.damage_interval.is_some()
        || p.motion
            .map_or(p.total_ticks - p.remaining_ticks, |m| m.age)
            < p.homing_delay
    {
        return None;
    }
    if let Some(at) = aimed_building(world, p) {
        return Some(at);
    }
    let at = if p.motion.is_some() {
        p.segment(delta).1
    } else {
        p.segment(0.0).0
    };
    let x = if p.aim_x >= 0.0 { p.aim_x } else { at.0 };
    let y = if p.aim_y >= 0.0 { p.aim_y } else { at.1 };
    let range = p.homing_range;
    let mut best = Candidate::default();
    let mut consider = |hit, kind, ux: f32, uy: f32| {
        if p.collided.contains(&hit) {
            return;
        }
        let size = unit_movement(kind).hit_size;
        let dx = ux - x;
        let dy = uy - y;
        let bounds = range + size / 2.0;
        let distance = dx * dx + dy * dy - size * size;
        if dx.abs() < bounds && dy.abs() < bounds && distance < range * range {
            best.consider(
                crate::game::unit_types::unit_target_priority(kind),
                distance,
                (ux, uy),
            );
        }
    };
    if p.collides_air {
        for player in world.players.iter() {
            if player.dead
                || player.team == p.team
                || player.team == 0
                || possessed_unit_id(world, *player.key()).is_some()
            {
                continue;
            }
            let kind = crate::network::combat::avatar::core_ship_type(world, &player);
            if !super::avatar::targetable(kind, !player.payloads.is_empty()) {
                continue;
            }
            consider(
                ProjectileHit::Player(player.unit_id),
                kind,
                player.x,
                player.y,
            );
        }
    }
    for u in world.enemies.iter() {
        if u.team == 0 || u.team == p.team || u.health <= 0.0 {
            continue;
        }
        let Some(stats) = unit_stats(u.unit_type) else {
            continue;
        };
        if !(stats.targetable || (stats.vulnerable_with_payloads && !u.payloads.is_empty())) {
            continue;
        }
        if crate::network::units::unit_check_target(u.elevation, p.collides_air, p.collides_ground)
        {
            consider(ProjectileHit::Unit(u.id), u.unit_type, u.x, u.y);
        }
    }
    if let Some((_, _, point)) = best.0 {
        return Some(point);
    }
    if !p.collides_ground {
        return None;
    }
    let core_capture = world.wave_rules.read().core_capture;
    let mut building = |pos, block, team, health| {
        if block == 0
            || (team == 0 && !core_capture)
            || p.collided.contains(&ProjectileHit::Building(pos))
        {
            return;
        }
        let stats = block_stats(block);
        if team == p.team {
            if !p.heals || health >= block_health(block) {
                return;
            }
        } else if !stats.targetable {
            return;
        }
        let (bx, by) = building_world_center(pos, block);
        let distance = (bx - x).hypot(by - y) - f32::from(stats.size) * 4.0;
        if distance < range {
            best.consider(stats.target_priority, distance, (bx, by));
        }
    };
    for b in world.tiles.iter() {
        building(b.position, b.block, b.team, b.health)
    }
    for b in world.base_buildings.iter() {
        if !world.tiles.contains_key(&b.position) {
            building(b.position, b.block, b.team, b.health)
        }
    }
    best.0.map(|(_, _, point)| point)
}
