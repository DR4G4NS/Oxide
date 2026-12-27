//! Dynamic explosions attenuate with distance and walls absorb energy along
//! individual rays. A crash instead hits each grounded structure in its disk.

use super::{DynamicWorld, FrameEmit};
use crate::game::content::{block_stats, unit_movement};
use crate::game::unit_types::unit_stats;
use crate::network::buildings::snapshot::is_core_block;
use crate::network::combat::{
    damage::{apply_incoming_unit_damage_in_world, damage_core_at},
    enemy::{damage_building, navigation_index, world_to_tile},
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
    resolve(world, out, hit, false);
}

/// A walker hits grounded enemies and sends ordinary, wall-attenuated
/// damage through buildings. It does not trigger dynamic explosions.
pub(crate) fn footfall(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    team: u8,
    at: (f32, f32),
    stats: &crate::game::unit_types::UnitStats,
) {
    let damage = stats.leg_splash_damage
        * crate::network::combat::projectiles::fire_damage_rule(world, team, false);
    resolve(
        world,
        out,
        Impact {
            ignore: Some(team),
            x: at.0,
            y: at.1,
            damage,
            radius: stats.leg_splash_range,
            crash: false,
        },
        true,
    );
}

fn resolve(world: &DynamicWorld, out: &dyn FrameEmit, hit: Impact, ground_only: bool) {
    if hit.damage <= 0.0 || hit.radius <= 0.0 {
        return;
    }
    if let Some(team) = hit.ignore.filter(|_| !ground_only) {
        if crate::network::combat::force::absorb_explosion(world, team, hit.x, hit.y, hit.damage) {
            return;
        }
    }
    if !hit.crash && !ground_only {
        super::wrecks::splash(
            world,
            hit.ignore,
            (hit.x, hit.y),
            hit.radius,
            1.,
            |x, y, _| hit.force(x, y).map(|r| r.0),
        );
    }
    let targets: Vec<_> = world
        .enemies
        .iter()
        .filter_map(|u| {
            if hit.ignore == Some(u.team)
                || u.health <= 0.0
                || !(u.elevation < 0.001 || (!ground_only && !hit.crash && u.elevation >= 0.09))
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
    if !hit.crash && !ground_only {
        let players: Vec<_> = world
            .players
            .iter()
            .filter(|p| !p.dead && hit.ignore != Some(p.team))
            .filter_map(|p| {
                hit.force(p.x, p.y).map(|(d, _)| {
                    (
                        p.unit_id,
                        crate::network::combat::avatar::core_ship_type(world, &p),
                        !p.payloads.is_empty(),
                        d,
                    )
                })
            })
            .collect();
        for (id, kind, loaded, damage) in players {
            if possessed_unit_id(world, id).is_none()
                && super::super::avatar::hittable_size(kind, loaded).is_some()
            {
                super::super::avatar::damage_avatar(world, out, id, damage, 1., -1, 0.);
            }
        }
    }
    if ground_only {
        defer_structure_damage(world, hit);
    } else {
        structures(world, out, hit);
    }
}

#[derive(Clone, Copy)]
struct Obstacle {
    pos: i32,
    block: i16,
    team: u8,
    health: f32,
}

/// Snapshot footprints once. The damage ray pays for each occupied cell,
/// including multiple cells on the same side of a large building.
fn obstacles(world: &DynamicWorld, hit: Impact) -> HashMap<(i32, i32), Obstacle> {
    use crate::network::world::{registered_core_teams, team_core_snapshot};
    let mut cells = HashMap::new();
    let (tx, ty) = (
        world_to_tile(hit.x).clamp(-101, world.width + 101),
        world_to_tile(hit.y).clamp(-101, world.height + 101),
    );
    let extent = if hit.crash {
        // Complete damage has no 100-tile ray limit. Bound the broad phase
        // by the map, including a possible origin just outside the border.
        (hit.radius / 8.).min(world.width.max(world.height) as f32 + 102.) as i32
    } else {
        (hit.radius / 8.0).min(100.0).ceil() as i32
    };
    let mut add = |pos: i32, block, team, health| {
        if Some(team) == hit.ignore || block == 0 || health <= 0.0 {
            return;
        }
        let size = i32::from(block_stats(block).size);
        let x = (pos >> 16) - (size - 1) / 2;
        let y = i32::from(pos as i16) - (size - 1) / 2;
        if tx + extent < x || tx - extent >= x + size || ty + extent < y || ty - extent >= y + size
        {
            return;
        }
        for cx in x..x + size {
            for cy in y..y + size {
                if navigation_index(world, cx, cy).is_some() {
                    cells.insert(
                        (cx - tx, cy - ty),
                        Obstacle {
                            pos,
                            block,
                            team,
                            health,
                        },
                    );
                }
            }
        }
    };
    if team_core_snapshot(world, 1).is_empty() {
        add(
            world.core_position,
            339,
            1,
            *world.game_state.core_health.read(),
        );
    }
    for team in registered_core_teams(world) {
        for c in team_core_snapshot(world, team) {
            add(c.position, c.block, team, c.health);
        }
    }
    for b in world.base_buildings.iter() {
        add(b.position, b.block, b.team, b.health)
    }
    for b in world.tiles.iter() {
        add(b.position, b.block, b.team, b.health)
    }
    cells
}

fn defer_structure_damage(world: &DynamicWorld, hit: Impact) {
    // Tile damage is a zero-delay task, run at the next clock update.
    // Damage and knockback to units happen on the landing frame.
    use crate::state::destruction::{DeathEffect, TimedEffect};
    world
        .game_state
        .extras
        .destruction
        .lock()
        .effects
        .push(TimedEffect {
            x: hit.x,
            y: hit.y,
            delay: 0.,
            action: DeathEffect::TileDamage {
                team: hit.ignore,
                damage: hit.damage,
                radius: hit.radius,
            },
        });
}

pub(in crate::network::combat) fn explosion_structures(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    area: crate::network::combat::AreaDamage,
    pierce: bool,
) {
    let hit = Impact {
        ignore: area.ignore,
        x: area.x,
        y: area.y,
        damage: area.damage,
        radius: area.radius,
        crash: pierce,
    };
    if pierce {
        structures(world, out, hit);
    } else {
        defer_structure_damage(world, hit);
    }
}

pub(in crate::network::combat) fn splash_structures(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    team: Option<u8>,
    x: f32,
    y: f32,
    damage: f32,
    radius: f32,
) -> bool {
    structures(
        world,
        out,
        Impact {
            ignore: team,
            x,
            y,
            damage,
            radius,
            crash: false,
        },
    )
}

/// Treads apply damage per occupied cell. A large building can take
/// more than one hit, but a cell vacated by an earlier hit is harmless.
pub(crate) fn crush(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    team: u8,
    pos: i32,
    damage: f32,
) -> bool {
    let Some(s) = crate::network::combat::targeting::at_tile(world, pos).filter(|b| b.team != team)
    else {
        return false;
    };
    damage_structure(
        world,
        out,
        Obstacle {
            pos: s.pos,
            block: s.block,
            team: s.team,
            health: s.health,
        },
        damage,
    );
    true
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

fn structures(world: &DynamicWorld, out: &dyn FrameEmit, hit: Impact) -> bool {
    if hit.damage <= 0. || hit.radius < 0. || (!hit.crash && hit.radius == 0.) {
        return false;
    }
    let cells = obstacles(world, hit);
    if cells.is_empty() {
        return false;
    }
    let mut changed = false;
    let radius = (hit.radius / 8.0).min(100.0);
    if hit.crash {
        let extent = i64::from((hit.radius / 8.) as i32);
        let mut positions: Vec<_> = cells
            .into_iter()
            .filter(|&((x, y), _)| i64::from(x).pow(2) + i64::from(y).pow(2) <= extent * extent)
            .collect();
        // Complete damage visits x first, then y, including each occupied
        // cell of a multiblock. Never scan a radius-sized empty square.
        positions.sort_unstable_by_key(|&(key, _)| key);
        for (_, tile) in positions {
            changed = true;
            damage_structure(world, out, tile, hit.damage);
        }
        return changed;
    }
    if let Some(&center) = cells.get(&(0, 0)) {
        let size = f32::from(block_stats(center.block).size);
        if size > 1.0 && center.health > hit.damage {
            damage_structure(world, out, center, hit.damage * size.min(radius * 0.4));
            return true;
        }
    }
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
            let Some(&tile) = cells.get(&key) else {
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
        changed |= amount > 0.0;
    }
    changed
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
