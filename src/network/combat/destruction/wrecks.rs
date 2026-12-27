//! A dead aircraft leaves all command and targeting lists. During its fall
//! it remains in the collision index until UnitDestroy, including the gap
//! below flight altitude in which neither air nor ground rounds can hit.
use super::super::damage::{apply_unit_armor, moving_body_entry, segment_hitbox_entry};
use super::{unit_movement, DynamicWorld, Wreck};
use crate::{game::bullet_catalog::BulletCollision, network::world::ProjectileHit};

use crate::state::destruction::FallingHitbox;
type Point = (f32, f32);

fn hitbox(w: &Wreck) -> Option<FallingHitbox> {
    w.hittable.then_some(FallingHitbox {
        id: w.unit.id,
        team: w.unit.team,
        kind: w.unit.kind,
        position: (w.unit.x, w.unit.y),
        previous: w.previous,
        elevation: w.elevation,
    })
}

pub(super) fn advance(world: &DynamicWorld, out: &dyn super::FrameEmit, dt: f32) -> bool {
    let queue = &world.game_state.extras.destruction;
    let bodies = std::mem::take(&mut queue.lock().wrecks);
    let mut changed = false;
    for mut w in bodies {
        let Some(stats) = super::unit_stats(w.unit.kind) else {
            continue;
        };
        w.previous = (w.unit.x, w.unit.y);
        w.unit.x += w.vx * dt;
        w.unit.y += w.vy * dt;
        let friction = (1. - w.drag * dt).max(0.);
        w.vx *= friction;
        w.vy *= friction;
        w.drag = 0.01;
        super::super::abilities::barriers::falling(world, out, &mut w, dt);
        // Engine trails and smoke sample the same Arc generator as hazards.
        {
            let mut state = queue.lock();
            if f64::from(state.rand.next_float()) < 0.1 * f64::from(dt) {
                state.rand.next_float();
                state.rand.next_float();
            }
            if f64::from(state.rand.next_float()) < 0.2 * f64::from(dt) {
                for _ in 0..4 {
                    state.rand.next_float();
                }
            }
        }
        w.elevation -= stats.fall_speed * dt;
        let landed =
            w.elevation < 0.001 || w.health <= -stats.health * stats.wreck_health_multiplier;
        let orphan = w.tether.is_some_and(|(pos, generation)| {
            world.tiles.get(&pos).is_none_or(|t| {
                t.generation != generation
                    || t.team != w.unit.team
                    || !matches!(t.block, 393..=395)
                    || t.health <= 0.
            })
        });
        if !landed && !orphan {
            queue.lock().wrecks.push(w);
            continue;
        }
        if let Some(body) = hitbox(&w) {
            queue.lock().landed.push(body);
        }
        if landed {
            super::destroy(world, out, w.unit, true);
        } else {
            let mut payload = vec![2];
            payload.extend_from_slice(&w.unit.id.to_be_bytes());
            if let Ok(frame) = super::frame_generated_packet(
                crate::network::protocol::UNIT_DESPAWN_PACKET_ID,
                &payload,
                false,
            ) {
                out.broadcast(frame);
            }
        }
        changed = true;
    }
    changed
}

pub(in crate::network::combat) fn contacts(
    world: &DynamicWorld,
    team: u8,
    from: Point,
    to: Point,
    collision: BulletCollision,
    physical: bool,
    targets: &mut Vec<(f32, ProjectileHit)>,
) {
    let state = world.game_state.extras.destruction.lock();
    let old = state.landed.iter().copied().filter(|_| physical);
    for w in state.wrecks.iter().filter_map(hitbox).chain(old) {
        if w.team == team
            || !(collision.air && w.elevation >= 0.09 || collision.ground && w.elevation < 0.001)
        {
            continue;
        }
        let (x, y) = w.position;
        let half = (unit_movement(w.kind).hit_size + collision.hit_size) * 0.5;
        let t = if physical {
            if from.0.min(to.0) >= x + half
                || from.0.max(to.0) <= x - half
                || from.1.min(to.1) >= y + half
                || from.1.max(to.1) <= y - half
            {
                continue;
            }
            let relative = (to.0 - (x - w.previous.0), to.1 - (y - w.previous.1));
            moving_body_entry(from, relative, w.previous, half)
        } else {
            segment_hitbox_entry(from, to, (x, y), half)
        };
        if let Some(t) = t {
            targets.push((t, ProjectileHit::Unit(w.id)));
        }
    }
}

pub(in crate::network::combat) fn impulse(
    world: &DynamicWorld,
    id: i32,
    velocity: impl FnOnce(i16, f32, f32) -> Option<Point>,
) {
    let mut state = world.game_state.extras.destruction.lock();
    if let Some(w) = state.wrecks.iter_mut().find(|w| w.unit.id == id) {
        if let Some((dx, dy)) = velocity(w.unit.kind, w.unit.x, w.unit.y) {
            w.vx += dx;
            w.vy += dy;
        }
    }
}

fn apply(w: &mut Wreck, damage: f32, armor: f32, rule: f32) {
    let armored = apply_unit_armor(damage, w.armor * armor);
    let amount = crate::network::units::scaled_damage(armored, w.health_multiplier, rule);
    let used = w.shield.max(0.).min(amount);
    w.shield -= used;
    w.health -= amount - used;
}

pub(in crate::network::combat) fn damage(world: &DynamicWorld, id: i32, amount: f32, armor: f32) {
    let rules = world.wave_rules.read();
    let mut state = world.game_state.extras.destruction.lock();
    if let Some(w) = state.wrecks.iter_mut().find(|w| w.unit.id == id) {
        let rule =
            rules.unit_health_multiplier * rules.team_rule(w.unit.team).unit_health_multiplier;
        apply(w, amount, armor, rule);
    }
}

pub(in crate::network::combat) fn splash(
    world: &DynamicWorld,
    ignore: Option<u8>,
    at: Point,
    radius: f32,
    armor: f32,
    scale: impl Fn(f32, f32, f32) -> Option<f32>,
) -> bool {
    let rules = world.wave_rules.read();
    let mut state = world.game_state.extras.destruction.lock();
    let mut changed = false;
    for w in &mut state.wrecks {
        if Some(w.unit.team) == ignore || w.elevation < 0.09 || !w.hittable {
            continue;
        }
        let size = unit_movement(w.unit.kind).hit_size;
        let Some(amount) = scale(w.unit.x, w.unit.y, size) else {
            continue;
        };
        let rule =
            rules.unit_health_multiplier * rules.team_rule(w.unit.team).unit_health_multiplier;
        apply(w, amount, armor, rule);
        let dx = w.unit.x - at.0;
        let dy = w.unit.y - at.1;
        let d2 = dx * dx + dy * dy;
        if d2 > 0. && size > 0. && radius > 0. {
            let momentum = (1. - d2.sqrt() / radius) * 2. / (size * size * std::f32::consts::PI);
            let k = (momentum * momentum / d2).sqrt();
            w.vx += dx * k;
            w.vy += dy * k;
        }
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests;
