//! Dynamic explosions attenuate with distance and walls absorb energy along
//! individual rays. A crash instead hits each grounded structure in its disk.

use super::{DynamicWorld, FrameEmit};
use crate::game::content::{block_stats, unit_movement};
use crate::game::unit_types::unit_stats;
use crate::network::buildings::{construction::dynamic_at, snapshot::is_core_block};
use crate::network::combat::{
    damage::{apply_incoming_unit_damage_in_world, damage_core_at, damage_player},
    enemy::{base_building_at, damage_building, navigation_index, world_to_tile},
    kill_enemy,
};
use crate::network::wire::encode::{
    encode_build_destroyed_frame, encode_build_health_update_frame,
};
use crate::network::world::possessed_unit_id;
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy)]
pub(super) struct Impact {
    pub ignore: Option<u8>,
    pub x: f32,
    pub y: f32,
    pub damage: f32,
    pub radius: f32,
    pub crash: bool,
}

impl Impact {
    fn force(self, x: f32, y: f32) -> Option<(f32, f32)> {
        let dx = x - self.x;
        let dy = y - self.y;
        let d2 = dx * dx + dy * dy;
        if d2 >= self.radius * self.radius {
            return None;
        }
        let fraction = if self.radius <= 0.00001 {
            1.0
        } else {
            1.0 - d2.sqrt() / self.radius
        };
        Some((self.damage * (fraction + (1.0 - fraction) * 0.4), fraction))
    }
}

pub(super) fn impact(world: &DynamicWorld, out: &dyn FrameEmit, hit: Impact) {
    if hit.damage <= 0.0 || hit.radius <= 0.0 {
        return;
    }
    if let Some(team) = hit.ignore {
        if crate::network::simulation::remaining::force_projector_absorbs_explosion(
            world, team, hit.x, hit.y, hit.damage,
        ) {
            return;
        }
    }
    let targets: Vec<_> = world
        .enemies
        .iter()
        .filter_map(|u| {
            if hit.ignore == Some(u.team)
                || u.health <= 0.0
                || !(u.elevation < 0.001 || (!hit.crash && u.elevation >= 0.09))
            {
                return None;
            }
            if unit_stats(u.unit_type).is_some_and(|s| {
                !s.hittable && !(s.vulnerable_with_payloads && !u.payloads.is_empty())
            }) {
                return None;
            }
            hit.force(u.x, u.y)
                .map(|(damage, fraction)| (u.id, damage, fraction))
        })
        .collect();
    let mut dead = Vec::new();
    for (id, damage, fraction) in targets {
        let Some(mut u) = world.enemies.get_mut(&id) else {
            continue;
        };
        let amount = apply_incoming_unit_damage_in_world(world, &u, damage, 1.0);
        let absorbed = u.shield.min(amount).max(0.0);
        u.shield -= absorbed;
        u.health -= amount - absorbed;
        if u.health <= 0.0 {
            dead.push(id);
        }
        let dx = u.x - hit.x;
        let dy = u.y - hit.y;
        let d2 = dx * dx + dy * dy;
        let size = unit_movement(u.unit_type).hit_size;
        if d2 > 0.0 && size > 0.0 {
            let momentum = fraction * 2.0 / (size * size * std::f32::consts::PI);
            let scale = (momentum * momentum / d2).sqrt();
            u.velocity_x += dx * scale;
            u.velocity_y += dy * scale;
        }
    }
    for id in dead {
        kill_enemy(world, out, id);
    }
    if !hit.crash {
        let players: Vec<_> = world
            .players
            .iter()
            .filter(|p| !p.dead && hit.ignore != Some(p.team))
            .filter_map(|p| hit.force(p.x, p.y).map(|(d, _)| (p.unit_id, d)))
            .collect();
        for (id, damage) in players {
            if possessed_unit_id(world, id).is_none() {
                damage_player(world, out, id, damage, -1, 0.0);
            }
        }
    }
    structures(world, out, hit);
}

#[derive(Clone, Copy)]
struct Obstacle {
    pos: i32,
    block: i16,
    team: u8,
    health: f32,
}

fn obstacle(world: &DynamicWorld, x: i32, y: i32, ignore: Option<u8>) -> Option<Obstacle> {
    navigation_index(world, x, y)?;
    let pos = (x << 16) | y;
    let tile = if let Some(t) = dynamic_at(world, pos) {
        Obstacle {
            pos: t.position,
            block: t.block,
            team: t.team,
            health: t.health,
        }
    } else if let Some(t) = base_building_at(world, pos) {
        Obstacle {
            pos: t.position,
            block: t.block,
            team: t.team,
            health: t.health,
        }
    } else if pos == world.core_position {
        Obstacle {
            pos,
            block: 339,
            team: 1,
            health: *world.game_state.core_health.read(),
        }
    } else {
        return None;
    };
    (tile.block != 0 && tile.health > 0.0 && ignore != Some(tile.team)).then_some(tile)
}

fn damage_structure(world: &DynamicWorld, out: &dyn FrameEmit, tile: Obstacle, damage: f32) {
    if damage <= 0.0 {
        return;
    }
    if is_core_block(tile.block) {
        damage_core_at(world, out, tile.team, tile.pos, damage);
    } else if let Some((destroyed, health)) = damage_building(world, tile.pos, damage) {
        let frame = if destroyed {
            encode_build_destroyed_frame(tile.pos)
        } else {
            encode_build_health_update_frame(&[(tile.pos, health)])
        };
        if let Ok(frame) = frame {
            out.broadcast(frame);
        }
    }
}

fn structures(world: &DynamicWorld, out: &dyn FrameEmit, hit: Impact) {
    let (tx, ty) = (world_to_tile(hit.x), world_to_tile(hit.y));
    let radius = (hit.radius / 8.0).min(100.0);
    if hit.crash {
        let extent = radius as i32;
        for x in -extent..=extent {
            for y in -extent..=extent {
                if x * x + y * y > extent * extent {
                    continue;
                }
                if let Some(tile) = obstacle(world, tx + x, ty + y, hit.ignore) {
                    damage_structure(world, out, tile, hit.damage);
                }
            }
        }
        return;
    }
    if let Some(center) = obstacle(world, tx, ty, hit.ignore) {
        let size = f32::from(block_stats(center.block).size);
        if size > 1.0 && center.health > hit.damage {
            damage_structure(world, out, center, hit.damage * size.min(radius * 0.4));
            return;
        }
    }
    let mut cached = HashMap::new();
    let mut hits = BTreeMap::new();
    let rays = (radius * std::f32::consts::TAU).ceil() as i32;
    let spacing = std::f64::consts::TAU / f64::from(rays);
    for ray in 0..=rays {
        let angle = f64::from(ray) * spacing;
        let end_x = (angle.cos() * f64::from(radius)) as i32;
        let end_y = (angle.sin() * f64::from(radius)) as i32;
        let mut paid = 0.0;
        for (dx, dy) in Ray::new(end_x, end_y) {
            let key = (dx, dy);
            let Some(tile) = *cached
                .entry(key)
                .or_insert_with(|| obstacle(world, tx + dx, ty + dy, hit.ignore))
            else {
                continue;
            };
            let relative = (dx * dx + dy * dy) as f32 / (radius * radius);
            let amount = hit.damage * ((1.0 - relative + 0.6) / 1.6) - paid;
            let (_, value) = hits.entry(key).or_insert((tile, 0.0f32));
            *value = value.max(amount);
            paid += tile.health;
            if paid >= amount {
                break;
            }
        }
    }
    for (tile, amount) in hits.into_values() {
        damage_structure(world, out, tile, amount);
    }
}

/// A four-connected line including the epicenter and excluding the outer
/// endpoint. Ties step in y, so adjacent rays agree on the boundary.
struct Ray {
    current: (i32, i32),
    end: (i32, i32),
    error: i32,
}
impl Ray {
    fn new(x: i32, y: i32) -> Self {
        Self {
            current: (0, 0),
            end: (x, y),
            error: x.abs() - y.abs(),
        }
    }
}
impl Iterator for Ray {
    type Item = (i32, i32);
    fn next(&mut self) -> Option<Self::Item> {
        let point = self.current;
        if point == self.end {
            return None;
        }
        let (x, y) = self.end;
        if 4 * self.error > x.abs() - y.abs() {
            self.error -= y.abs();
            self.current.0 += x.signum();
        } else {
            self.error += x.abs();
            self.current.1 += y.signum();
        }
        Some(point)
    }
}
