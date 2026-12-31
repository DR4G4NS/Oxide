//! Layered circle contacts. Keep the result separate from authoritative
//! positions until the following frame. That also preserves movement done
//! by a controller after physics sampled the previous position.
pub(crate) mod checkpoint;

use super::{
    collision::Hitbox,
    nearby::{Entry, Index},
    steering::scale,
};
use crate::{
    game::{arc_cos, arc_sin, content::unit_movement},
    network::{
        combat::unit_combat::{collision_layer_at, unit_collision_layer},
        world::{ControlledUnit, DynamicWorld, EnemyUnit},
    },
    state::physics::{Layer, Physics},
};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy)]
struct Contact {
    id: i32,
    layer: usize,
    mass: f32,
}

type Body = Entry<Contact>;

impl DynamicWorld {
    pub(crate) fn register_body(&self, u: &EnemyUnit) {
        self.register_contact(u.id, u.unit_type, unit_collision_layer(u) as usize);
    }

    pub(crate) fn register_core_ship(&self, id: i32, kind: i16) {
        self.register_contact(id, kind, if unit_movement(kind).flying { 2 } else { 0 });
    }

    fn register_contact(&self, id: i32, kind: i16, layer: usize) {
        if self.try_register_unit(id) {
            let movement = unit_movement(kind);
            if movement.physics && movement.hit_size > 0. {
                self.game_state
                    .extras
                    .physics
                    .lock()
                    .arrivals
                    .push((id, layer));
            }
        }
    }
}

// A kill can move the last ship to a ground unit's slot in Groups.unit.
// Physics applies that removal only to the original body's layer. Flush
// even short-lived units before the swaps to preserve both orders.
fn flush(frame: &mut Physics) -> HashSet<i32> {
    let mut known: HashSet<_> = frame.members.iter().map(|p| p.0).collect();
    for (id, layer) in frame.arrivals.drain(..) {
        if known.insert(id) {
            frame.layers[layer].ids.push(id);
            frame.members.push((id, layer));
        }
    }
    known
}

fn roster(world: &DynamicWorld) -> HashMap<i32, Body> {
    let mut units = HashMap::with_capacity(world.enemies.len() + world.players.len());
    let mut add = |id, kind, x: f32, y: f32, layer| {
        let movement = unit_movement(kind);
        let size = movement.hit_size;
        if movement.physics && size > 0. && x.is_finite() && y.is_finite() {
            let mass = size * size * std::f32::consts::PI;
            units.insert(
                id,
                Body {
                    x,
                    y,
                    size: size * 0.6 * 2.,
                    value: Contact { id, layer, mass },
                },
            );
        }
    };
    for unit in world.enemies.iter() {
        add(
            *unit.key(),
            unit.unit_type,
            unit.x,
            unit.y,
            unit_collision_layer(&unit) as usize,
        );
    }
    // UnitDeath leaves the aircraft in the physics layer. Its body
    // keeps the old slot and can still displace other ships until impact.
    for flight in &world.game_state.extras.destruction.lock().wrecks {
        let unit = &flight.unit;
        add(
            unit.id,
            unit.unit_type,
            unit.x,
            unit.y,
            collision_layer_at(unit.unit_type, flight.elevation) as usize,
        );
    }
    let avatars = world
        .players
        .iter()
        .filter(|p| !p.dead)
        .map(|p| {
            (
                p.unit_id,
                crate::network::combat::avatar::core_ship_type(world, &p),
                p.x,
                p.y,
            )
        })
        .collect::<Vec<_>>();
    for (id, kind, x, y) in avatars {
        if world
            .player_sessions
            .get(&id)
            .is_some_and(|p| p.controlled_unit != ControlledUnit::Core)
        {
            continue;
        }

        add(
            id,
            kind,
            x,
            y,
            if unit_movement(kind).flying { 2 } else { 0 },
        );
    }
    units
}

fn remove(group: &mut Vec<i32>, id: i32) {
    if let Some(i) = group.iter().position(|&old| old == id) {
        group.swap_remove(i);
    }
}

/// Each layer keeps its own insertion order. A change of elevation
/// swaps out a member from the old layer and appends it to the new one.
fn synchronize(world: &DynamicWorld, frame: &mut Physics, live: &HashMap<i32, Body>) {
    let known = flush(frame);
    let mut arrivals: Vec<_> = live
        .keys()
        .copied()
        .filter(|id| !known.contains(id))
        .collect();
    // Legacy saves without a contact frame only carry unit group order.
    if arrivals.len() > 1 {
        let order = world.unit_group_order.lock();
        arrivals.sort_unstable_by_key(|&id| (order.slot(id).unwrap_or(usize::MAX), id));
    }
    reconcile(frame, arrivals, |id| {
        live.get(&id).map(|body| body.value.layer)
    });
}

// A checkpoint drops disconnected pilots and removed units using the same
// swaps as the next contact pass. New bodies join before the removals.
fn reconcile(frame: &mut Physics, arrivals: Vec<i32>, layer_of: impl Fn(i32) -> Option<usize>) {
    for id in arrivals {
        let layer = layer_of(id).expect("arrival has a contact layer");
        frame.layers[layer].ids.push(id);
        frame.members.push((id, layer));
    }
    let mut i = 0;
    while i < frame.members.len() {
        let (id, old) = frame.members[i];
        let Some(layer) = layer_of(id) else {
            frame.members.swap_remove(i);
            remove(&mut frame.layers[old].ids, id);
            continue;
        };
        if layer != old {
            remove(&mut frame.layers[old].ids, id);
            frame.layers[layer].ids.push(id);
            frame.members[i].1 = layer;
        }
        i += 1;
    }
}

fn solve(
    world: &DynamicWorld,
    layer: &mut Layer,
    live: &HashMap<i32, Body>,
    out: &mut Vec<(i32, f32, f32)>,
) {
    if layer.ids.len() < 2 {
        return;
    }
    let mut bodies = layer.ids.iter().map(|id| live[id]).collect::<Vec<_>>();
    let index = Index::physics(world, &bodies);
    let mut hits = vec![];
    for i in 0..bodies.len() {
        hits.clear();
        index.intersect(&bodies, &bodies[i], &mut hits);
        for &j in &hits {
            if j <= i {
                continue;
            }
            let a = bodies[i];
            let b = bodies[j];
            let (dx, dy) = (a.x - b.x, a.y - b.y);
            let length2 = dx * dx + dy * dy;
            let span = (a.size + b.size) * 0.5;
            if length2 >= span * span {
                continue;
            }
            let depth = span - length2.sqrt();
            let (sx, sy) = if dx == 0. && dy == 0. {
                let angle = (layer.rng.next_float() * 360.).to_radians();
                (arc_cos(angle) * depth, arc_sin(angle) * depth)
            } else {
                scale((dx, dy), depth)
            };
            let mass = a.value.mass + b.value.mass;
            let (wa, wb) = (b.value.mass / mass, a.value.mass / mass);
            bodies[i].x += sx * wa / 1.25;
            bodies[i].y += sy * wa / 1.25;
            bodies[j].x -= sx * wb / 1.25;
            bodies[j].y -= sy * wb / 1.25;
        }
        let body = bodies[i];
        let prior = live[&body.value.id];
        if body.x != prior.x || body.y != prior.y {
            out.push((body.value.id, body.x - prior.x, body.y - prior.y));
        }
    }
}

fn apply(world: &DynamicWorld, offsets: Vec<(i32, f32, f32)>) -> bool {
    if offsets.is_empty() {
        return false;
    }
    // Resolve the pending IDs against the current owners. Release the
    // destruction queue before sweeping a translated hitbox through tiles.
    let queue = &world.game_state.extras.destruction;
    let flights: HashMap<_, _> = queue
        .lock()
        .wrecks
        .iter()
        .enumerate()
        .map(|(index, w)| (w.unit.id, (index, Hitbox::of(&w.unit, w.elevation))))
        .collect();
    let mut changed = false;
    for (id, dx, dy) in offsets {
        if let Some(&(index, hitbox)) = flights.get(&id) {
            if let Some(point) = hitbox.moved(world, dx, dy) {
                if let Some(w) = queue
                    .lock()
                    .wrecks
                    .get_mut(index)
                    .filter(|w| w.unit.id == id)
                {
                    (w.unit.x, w.unit.y) = point;
                    changed = true;
                }
            }
            continue;
        }
        let snapshot = world
            .enemies
            .get(&id)
            .map(|unit| Hitbox::of(&unit, unit.elevation));
        if let Some(hitbox) = snapshot {
            if let Some(point) = hitbox.moved(world, dx, dy) {
                if let Some(mut live) = world.enemies.get_mut(&id) {
                    (live.x, live.y) = point;
                    changed = true;
                }
            }
        } else if world
            .player_sessions
            .get(&id)
            .is_none_or(|s| s.controlled_unit == ControlledUnit::Core)
        {
            if let Some(mut p) = world.players.get_mut(&id).filter(|p| !p.dead) {
                p.x += dx;
                p.y += dy;
                changed = true;
            }
        }
    }
    changed
}

pub(crate) fn begin(world: &DynamicWorld) -> bool {
    let state = &world.game_state.extras.physics;
    let prior = std::mem::take(&mut state.lock().pending);
    let changed = apply(world, prior);
    let live = roster(world);
    let mut frame = state.lock();
    synchronize(world, &mut frame, &live);
    let Physics {
        layers, pending, ..
    } = &mut *frame;
    for layer in layers {
        solve(world, layer, &live, pending);
    }
    changed
}
