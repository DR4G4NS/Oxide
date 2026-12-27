//! A ray sees the same building at each cell of its footprint while computing
//! the cutoff distance. The damage pass deduplicates by building origin.
use super::{distance, Point};
use crate::game::bullet_catalog::{bullet_collision, BulletStats};
use crate::game::content::{block_health, block_size, block_stats, block_under_bullets};
use crate::network::buildings::{construction::building_world_center, power::raycast_tiles};
use crate::network::combat::{
    damage::{segment_hitbox_entry, unit_line_targets},
    world_to_tile,
};
use crate::network::world::{
    registered_core_teams, team_core_snapshot, DynamicWorld, Projectile, ProjectileHit, TeamCore,
};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy)]
pub(super) struct Contact {
    pub target: ProjectileHit,
    pub point: Point,
    pub center: Point,
    pub health: f32,
    pub shield: f32,
    pub building: Option<Structure>,
}

#[derive(Clone, Copy)]
pub(super) struct Structure {
    pub pos: i32,
    pub block: i16,
    pub team: u8,
    pub max: f32,
    hp: f32,
    core: bool,
}

impl Structure {
    fn hit(self, point: Point) -> Contact {
        Contact {
            target: if self.core {
                ProjectileHit::Core(self.team, self.pos)
            } else {
                ProjectileHit::Building(self.pos)
            },
            center: building_world_center(self.pos, self.block),
            point,
            health: self.hp,
            shield: 0.0,
            building: Some(self),
        }
    }
}

fn pack(x: i32, y: i32) -> i32 {
    (x << 16) | i32::from(y as u16)
}
fn cell((x, y): Point) -> i32 {
    pack(world_to_tile(x), world_to_tile(y))
}
fn center(pos: i32) -> Point {
    ((pos >> 16) as f32 * 8.0, pos as i16 as f32 * 8.0)
}

// Diagonal crossings are split into two cardinal steps for the damage pass.
fn walk(start: Point, end: Point, mut visit: impl FnMut(i32)) {
    let (mut x, mut y) = (world_to_tile(start.0), world_to_tile(start.1));
    let (tx, ty) = (world_to_tile(end.0), world_to_tile(end.1));
    let (dx, dy) = ((tx - x).abs(), (ty - y).abs());
    let (sx, sy) = ((tx - x).signum(), (ty - y).signum());
    let mut error = dx - dy;
    for _ in 0..=dx + dy {
        visit(pack(x, y));
        if 4 * error > dx - dy {
            x += sx;
            error -= dy;
        } else {
            y += sy;
            error += dx;
        }
    }
}

pub(super) struct Ray<'a> {
    world: &'a DynamicWorld,
    start: Point,
    angle: f32,
    cells: HashMap<i32, Structure>,
}

impl<'a> Ray<'a> {
    pub fn new(
        world: &'a DynamicWorld,
        p: &Projectile,
        start: Point,
        angle: f32,
        range: f32,
    ) -> Self {
        let mut ray = Self {
            world,
            start,
            angle,
            cells: HashMap::new(),
        };
        let collision = bullet_collision(p.bullet_id);
        if !collision.ground || !collision.tiles {
            return ray;
        }
        let end = ray.end(range);
        let mut origins = HashSet::new();
        let mut insert = |b: Structure| {
            if !origins.insert(b.pos) || b.block == 0 || b.hp <= 0.0 {
                return;
            }
            let size = i32::from(block_size(b.block));
            let c = building_world_center(b.pos, b.block);
            if segment_hitbox_entry(start, end, c, size as f32 * 4.0 + 16.0).is_none() {
                return;
            }
            let x = (b.pos >> 16) - (size - 1) / 2;
            let y = i32::from(b.pos as i16) - (size - 1) / 2;
            for a in x..x + size {
                for b_y in y..y + size {
                    ray.cells.insert(pack(a, b_y), b);
                }
            }
        };
        let mut teams = registered_core_teams(world);
        if !teams.contains(&1) {
            teams.push(1);
        }
        for team in teams {
            let mut cores = team_core_snapshot(world, team);
            if team == 1 && cores.is_empty() {
                cores.push(TeamCore {
                    position: world.core_position,
                    block: 339,
                    health: *world.game_state.core_health.read(),
                    max_health: world.core_max_health,
                });
            }
            for core in cores {
                insert(Structure {
                    pos: core.position,
                    team,
                    block: core.block,
                    hp: core.health,
                    max: core.max_health,
                    core: true,
                });
            }
        }
        for b in world.tiles.iter() {
            insert(Structure {
                pos: b.position,
                team: b.team,
                block: b.block,
                hp: crate::network::buildings::snapshot::dynamic_tile_health(&b),
                max: block_health(b.block),
                core: false,
            });
        }
        for b in world.base_buildings.iter() {
            insert(Structure {
                pos: b.position,
                team: b.team,
                block: b.block,
                hp: b.health,
                max: block_health(b.block),
                core: false,
            });
        }
        ray
    }

    fn end(&self, length: f32) -> Point {
        let (x, y) = self.start;
        let a = f64::from(self.angle.to_radians());
        (x + length * a.cos() as f32, y + length * a.sin() as f32)
    }
    fn exposed(&self, p: &Projectile, stats: &BulletStats, b: Structure, at: i32) -> bool {
        if b.block == crate::network::buildings::dummy::BLOCK {
            return false;
        }
        if !block_under_bullets(b.block)
            || b.team == p.team
            || stats.hit_under
            || (p.aim_x == -1.0 && p.aim_y == -1.0)
        {
            return true;
        }
        let aim = cell((p.aim_x, p.aim_y));
        self.cells.get(&aim).is_some_and(|a| a.pos == b.pos)
            || stats.pierce
                && distance(self.start, center(at)) > distance(self.start, center(aim)) + 2.0
    }

    fn bodies(&self, p: &Projectile, end: Point, padding: f32) -> Vec<Contact> {
        let mut collision = bullet_collision(p.bullet_id);
        collision.hit_size = padding * 2.0;
        unit_line_targets(self.world, p.team, self.start, end, collision)
            .into_iter()
            .filter_map(|(t, target)| {
                let (center, health, shield) = match target {
                    ProjectileHit::Unit(id) => self
                        .world
                        .enemies
                        .get(&id)
                        .map(|u| ((u.x, u.y), u.health, u.shield))?,
                    ProjectileHit::Player(id) => self
                        .world
                        .players
                        .get(&id)
                        .map(|u| ((u.x, u.y), u.health, u.shield))?,
                    _ => return None,
                };
                let (x, y) = self.start;
                Some(Contact {
                    target,
                    point: (x + t * (end.0 - x), y + t * (end.1 - y)),
                    center,
                    health,
                    shield,
                    building: None,
                })
            })
            .collect()
    }

    pub fn reach(&self, p: &Projectile, stats: &BulletStats, length: f32, first: bool) -> f32 {
        let laser = stats.laser_absorb && stats.rail_length <= 0.0;
        let capped = stats.pierce_cap > 0;
        if !laser && !capped {
            return length;
        }
        let end = self.end(length);
        let mut distances = Vec::new();
        let mut limit = f32::INFINITY;
        raycast_tiles(cell(self.start), cell(end), |at| {
            let Some(&b) = self.cells.get(&at).filter(|b| b.team != p.team) else {
                return false;
            };
            let absorb = laser && block_stats(b.block).absorb_lasers;
            if !first && !capped {
                if absorb {
                    limit = distance(self.start, center(at)).max(6.0);
                }
                return absorb;
            }
            if !self.exposed(p, stats, b, at) {
                return false;
            }
            let d = distance(self.start, building_world_center(b.pos, b.block));
            distances.push(d);
            if absorb {
                limit = d;
            }
            absorb
        });
        if !first && !capped && limit.is_finite() {
            return limit;
        }
        let mut result = length;
        if capped {
            distances.extend(
                self.bodies(p, end, 0.0)
                    .into_iter()
                    .map(|u| distance(self.start, u.center)),
            );
            distances.sort_unstable_by(f32::total_cmp);
            if let Some(stop) = distances.get(stats.pierce_cap as usize - 1) {
                result = stop.max(6.0);
            }
        }
        result.min(limit)
    }

    /// Point lasers collide only at their moving endpoint, including all
    /// hittable units whose hitboxes intersect the one-unit square there.
    pub fn point(&self, p: &Projectile) -> Vec<Contact> {
        let mut targets = Vec::new();
        if let Some(building) = self
            .cells
            .get(&cell(self.start))
            .filter(|b| b.team != p.team)
        {
            targets.push(building.hit(self.start));
        }
        targets.extend(self.bodies(p, self.start, 0.5));
        targets
    }

    pub fn contacts(&self, p: &Projectile, stats: &BulletStats, length: f32) -> Vec<Contact> {
        let mut hits = Vec::new();
        let mut visited = HashSet::new();
        let end = self.end(length);
        walk(self.start, end, |at| {
            let Some(&b) = self.cells.get(&at) else {
                return;
            };
            if !self.exposed(p, stats, b, at)
                || (b.team == p.team && (stats.rail_length > 0.0 || p.heals && b.hp >= b.max))
                || !visited.insert(b.pos)
            {
                return;
            }
            let point = center(at);
            hits.push(b.hit(point));
            for (dx, dy) in [(1, 0), (0, 1), (-1, 0), (0, -1)] {
                let other = pack((at >> 16) + dx, i32::from(at as i16) + dy);
                let Some(&neighbor) = self.cells.get(&other) else {
                    continue;
                };
                if (stats.large_hit
                    || segment_hitbox_entry(self.start, end, center(other), 4.0).is_some())
                    && self.exposed(p, stats, neighbor, at)
                    && visited.insert(neighbor.pos)
                {
                    // The adjacent contact uses a world-space x offset and a tile-space y offset.
                    hits.push(neighbor.hit((point.0 + dx as f32, point.1 + dy as f32 * 8.0)));
                }
            }
        });
        hits.extend(self.bodies(p, end, 3.0));
        let d2 = |p: Point| (p.0 - self.start.0).powi(2) + (p.1 - self.start.1).powi(2);
        hits.sort_by(|a, b| d2(a.point).total_cmp(&d2(b.point)));
        hits
    }

    pub fn sap(&self, p: &Projectile, end: Point) -> Option<Contact> {
        let mut wall = None;
        raycast_tiles(cell(self.start), cell(end), |at| {
            if let Some(b) = self.cells.get(&at).filter(|b| b.team != p.team) {
                wall = Some(b.hit(building_world_center(b.pos, b.block)));
            }
            wall.is_some()
        });
        let mut hit = wall
            .into_iter()
            .chain(self.bodies(p, end, 3.0))
            .min_by(|a, b| {
                distance(self.start, a.center).total_cmp(&distance(self.start, b.center))
            })?;
        hit.point = hit.center;
        Some(hit)
    }
}
