//! Collision candidates are visited in team and quadtree order. The tree
//! partitions last positions, then tests the live hitboxes. Narrow-phase
//! entry is measured in the moving unit's frame of reference.
use super::{avatar, destruction::wrecks, unit_hit_size};
use crate::{
    game::{bullet_catalog::BulletCollision, unit_types::unit_stats},
    network::{
        units::{
            nearby::{Entry, Index},
            unit_check_target,
        },
        world::{possessed_unit_id, DynamicWorld, ProjectileHit},
    },
};
use std::collections::{BTreeMap, HashMap};

type Point = (f32, f32);

#[derive(Clone, Copy)]
struct Body {
    id: ProjectileHit,
    current: Point,
    last: Point,
    elevation: f32,
    hittable: bool,
}

struct Layer {
    team: u8,
    tree: Index,
    units: Vec<Entry<Body>>,
}

pub(super) struct Frame(Vec<Layer>);

#[derive(Clone, Copy)]
struct Box2 {
    left: f32,
    bottom: f32,
    width: f32,
    height: f32,
}

impl Box2 {
    fn at(center: Point, size: f32) -> Self {
        Self {
            left: center.0 - size * 0.5,
            bottom: center.1 - size * 0.5,
            width: size,
            height: size,
        }
    }
    fn offset(self, from: Point, to: Point) -> Self {
        Self {
            left: self.left + (to.0 - from.0),
            bottom: self.bottom + (to.1 - from.1),
            ..self
        }
    }
    fn overlaps(self, other: Self) -> bool {
        self.left < other.left + other.width
            && self.left + self.width > other.left
            && self.bottom < other.bottom + other.height
            && self.bottom + self.height > other.bottom
    }
    fn union(self, b: Self) -> Self {
        let left = self.left.min(b.left);
        let bottom = self.bottom.min(b.bottom);
        Self {
            left,
            bottom,
            width: (self.left + self.width).max(b.left + b.width) - left,
            height: (self.bottom + self.height).max(b.bottom + b.height) - bottom,
        }
    }
}

fn contact(shot: Box2, body: Box2, velocity: Point) -> Option<f32> {
    // The denominator is signed. On a stationary axis the negative
    // direction is chosen, preserving the stock boundary behavior.
    let times = |start: f32, end: f32, low: f32, high: f32, speed: f32| {
        let a = (low - end) / speed;
        let b = (high - start) / speed;
        if speed > 0. {
            (a, b)
        } else {
            (b, a)
        }
    };
    let x = times(
        shot.left,
        shot.left + shot.width,
        body.left,
        body.left + body.width,
        velocity.0,
    );
    let y = times(
        shot.bottom,
        shot.bottom + shot.height,
        body.bottom,
        body.bottom + body.height,
        velocity.1,
    );
    if x.0 > 1. || y.0 > 1. || x.1 < 0. || y.1 < 0. {
        return None;
    }
    if x.0.is_nan() || y.0.is_nan() {
        return Some(f32::NAN);
    }
    let enter = x.0.max(y.0);
    (x.1.is_nan() || y.1.is_nan() || enter <= x.1.min(y.1)).then_some(enter)
}

impl Frame {
    pub(super) fn new(w: &DynamicWorld) -> Self {
        let previous: HashMap<_, _> = w
            .game_state
            .extras
            .unit_motion
            .lock()
            .iter()
            .map(|(&id, m)| (id, m.position))
            .collect();
        let mut teams = BTreeMap::<u8, Vec<Entry<Body>>>::new();
        let mut insert = |team: u8, size: f32, body: Body| {
            teams.entry(team).or_default().push(Entry {
                x: body.last.0,
                y: body.last.1,
                size,
                value: body,
            });
        };
        for id in w.active_unit_ids() {
            let Some(u) = w.enemies.get(&id) else {
                continue;
            };
            if u.health <= 0. {
                continue;
            }
            let current = (u.x, u.y);
            let hittable = unit_stats(u.unit_type).is_some_and(|s| {
                s.hittable || s.vulnerable_with_payloads && !u.payloads.is_empty()
            });
            insert(
                u.team,
                u.hit_size(),
                Body {
                    id: ProjectileHit::Unit(id),
                    current,
                    last: previous.get(&id).copied().unwrap_or(current),
                    elevation: u.elevation,
                    hittable,
                },
            );
        }
        let mut players: Vec<_> = w
            .players
            .iter()
            .filter(|p| !p.dead)
            .map(|p| {
                (
                    p.unit_id,
                    p.team,
                    crate::network::combat::avatar::core_ship_type(w, &p),
                    p.x,
                    p.y,
                    !p.payloads.is_empty(),
                )
            })
            .collect();
        players.sort_unstable_by_key(|p| p.0);
        for (id, team, kind, x, y, loaded) in players {
            if possessed_unit_id(w, id).is_some() {
                continue;
            }
            insert(
                team,
                unit_hit_size(kind),
                Body {
                    id: ProjectileHit::Player(id),
                    current: (x, y),
                    last: previous.get(&id).copied().unwrap_or((x, y)),
                    elevation: 1.,
                    hittable: avatar::hittable_size(kind, loaded).is_some(),
                },
            );
        }
        let falling = wrecks::physics_bodies(w);
        let slots: HashMap<_, _> = if falling.is_empty() {
            HashMap::new()
        } else {
            w.unit_group_order
                .lock()
                .iter()
                .enumerate()
                .map(|(i, &id)| (id, i))
                .collect()
        };
        for b in falling {
            insert(
                b.team,
                unit_hit_size(b.kind),
                Body {
                    id: ProjectileHit::Unit(b.id),
                    current: b.position,
                    last: b.previous,
                    elevation: b.elevation,
                    hittable: b.hittable,
                },
            );
        }
        Self(
            teams
                .into_iter()
                .map(|(team, mut units)| {
                    // A falling unit keeps its original group slot until
                    // impact, even though it no longer has live commands.
                    if !slots.is_empty() {
                        units.sort_by_key(|entry| match entry.value.id {
                            ProjectileHit::Unit(id) => {
                                slots.get(&id).copied().unwrap_or(usize::MAX)
                            }
                            _ => usize::MAX,
                        });
                    }
                    let tree = Index::team(w, &units);
                    for u in &mut units {
                        (u.x, u.y) = u.value.current;
                    }
                    Layer { team, tree, units }
                })
                .collect(),
        )
    }

    /// Intersect the unit index without checking projectile eligibility.
    /// Lightning can branch to a body even when it cannot damage it.
    pub(super) fn nearby_enemies(
        &self,
        team: u8,
        area: [f32; 4],
        mut visit: impl FnMut(i32, Point, f32),
    ) {
        for layer in self.0.iter().filter(|l| l.team != team) {
            layer.tree.visit_rect(&layer.units, area, &mut |entry| {
                let b = entry.value;
                if let ProjectileHit::Unit(id) | ProjectileHit::Player(id) = b.id {
                    visit(id, b.current, b.elevation);
                }
            });
        }
    }

    pub(super) fn contacts(
        &self,
        team: u8,
        from: Point,
        to: Point,
        collision: BulletCollision,
    ) -> Vec<(Point, ProjectileHit)> {
        let mut hits = Vec::new();
        let shot = Box2::at(to, collision.hit_size);
        let start = shot.offset(to, from);
        let path = shot.union(start);
        let query = [path.left, path.bottom, path.width, path.height];
        let mut bounds = path;
        for layer in &self.0 {
            if layer.team == team {
                continue;
            }
            layer.tree.visit_rect(&layer.units, query, &mut |e| {
                let u = e.value;
                let now = Box2::at(u.current, e.size);
                if !bounds.overlaps(now) {
                    return;
                }
                // EntityCollisions reuses its second rectangle during the
                // contact check, including a candidate rejected by its mask.
                bounds = now.offset(u.current, u.last);
                if !u.hittable || !unit_check_target(u.elevation, collision.air, collision.ground) {
                    return;
                }
                let velocity = (
                    (to.0 - from.0) - (u.current.0 - u.last.0),
                    (to.1 - from.1) - (u.current.1 - u.last.1),
                );
                let point = if start.overlaps(bounds) {
                    // An initial intersection reports the current bullet center.
                    to
                } else if let Some(t) = contact(start, bounds, velocity) {
                    (
                        start.left + 0.5 * start.width + (to.0 - from.0) * t,
                        start.bottom + 0.5 * start.height + (to.1 - from.1) * t,
                    )
                } else {
                    return;
                };
                hits.push((point, u.id));
            });
        }
        hits
    }
}

#[cfg(test)]
mod tests;
