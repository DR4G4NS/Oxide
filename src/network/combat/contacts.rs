//! The physics pass indexes the bullet group once, before units and
//! buildings update. Newly fired rounds move in this tick's bullet pass,
//! but cannot be queried by another shield until the next physics pass.
mod references;
use super::flight_order::Group;
use crate::{
    game::bullet_catalog::{bullet_collision, bullet_stats},
    network::{
        units::nearby,
        world::{DynamicWorld, Projectile},
    },
    state::physics::{BulletContact, BulletFrame},
};
use std::sync::Arc;

fn sample(world: &DynamicWorld) -> Arc<[nearby::Entry<i32>]> {
    if world.projectiles.is_empty() {
        return Arc::default();
    }
    let ids = Group::ordered(
        world,
        world.game_state.extras.projectile_order.lock().clone(),
    );
    let shots = ids
        .into_iter()
        .filter_map(|id| {
            let p = world.projectiles.get(&id)?;
            let (x, y) = p.segment(0.).0;
            Some(nearby::Entry {
                x,
                y,
                size: bullet_collision(p.bullet_id).hit_size,
                value: id,
            })
        })
        .collect();
    nearby::physics_order(world, shots).into()
}

pub(crate) fn begin(world: &DynamicWorld) {
    // Groups.updatePooling runs after Time.run tasks, before physics.
    let sweep = world
        .game_state
        .extras
        .destruction
        .lock()
        .timers
        .next_frame();
    if sweep {
        references::collect(world);
    }
    let order = sample(world);
    *world.game_state.extras.bullet_frame.lock() = Some(BulletFrame {
        order,
        ..Default::default()
    });
}

pub(super) fn end(world: &DynamicWorld) {
    world.game_state.extras.bullet_frame.lock().take();
}

pub(super) fn order(world: &DynamicWorld) -> Arc<[nearby::Entry<i32>]> {
    let order = world
        .game_state
        .extras
        .bullet_frame
        .lock()
        .as_ref()
        .map(|q| q.order.clone());
    order.unwrap_or_else(|| sample(world))
}

fn view(p: &Projectile, absorbed: bool) -> BulletContact {
    BulletContact {
        team: p.team,
        kind: p.bullet_id,
        at: p.segment(0.).0,
        velocity: p.motion.map_or((0., 0.), |m| (m.vx, m.vy)),
        delta: p.motion.map_or((0., 0.), |m| m.delta),
        damage: p.damage,
        absorbed,
    }
}

pub(super) fn lookup(world: &DynamicWorld, id: i32) -> Option<BulletContact> {
    if let Some(p) = world.projectiles.get(&id) {
        return Some(view(&p, false));
    }
    world
        .game_state
        .extras
        .bullet_frame
        .lock()
        .as_ref()?
        .removed
        .get(&id)
        .copied()
}

pub(super) fn record(world: &DynamicWorld, id: i32, shot: BulletContact) {
    if let Some(state) = world.game_state.extras.bullet_frame.lock().as_mut() {
        state.removed.insert(id, shot);
    }
}

/// Removal and the associated despawn effects occur only once. Arc's unit
/// fields can charge again for the same object. A projector checks absorbed.
pub(super) fn intercept(world: &DynamicWorld, id: i32, absorbed: bool) -> Option<Projectile> {
    if let Some(p) = Group::intercept(world, id) {
        p.retire(world, id);
        record(world, id, view(&p, absorbed));
        Some(p)
    } else {
        if let Some(shot) = world
            .game_state
            .extras
            .bullet_frame
            .lock()
            .as_mut()
            .and_then(|q| q.removed.get_mut(&id))
        {
            shot.absorbed |= absorbed;
        }
        None
    }
}

/// A shockwave and a point-defense round both reduce damage. A lethal
/// interception runs the normal despawn callback, including child rounds.
pub(super) fn damage(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    id: i32,
    amount: f32,
) {
    let lethal = world.projectiles.get_mut(&id).is_some_and(|mut p| {
        if p.damage > amount {
            p.damage -= amount;
            false
        } else {
            true
        }
    });
    if lethal {
        if let Some(p) = intercept(world, id, false) {
            let at = crate::network::economy::projectile_position(&p);
            super::projectiles::despawn(world, out, &p, at);
            super::secondary::on_remove(world, out, &p, at, false);
        }
    } else if let Some(p) = world
        .game_state
        .extras
        .bullet_frame
        .lock()
        .as_mut()
        .and_then(|q| q.removed.get_mut(&id))
    {
        if p.damage > amount {
            p.damage -= amount;
        }
    }
}

pub(super) fn closest(world: &DynamicWorld, team: u8, at: (f32, f32), range: f32) -> Option<i32> {
    if world.projectiles.is_empty() {
        return None;
    }
    // Seq.min(predicate, distance) replaces its previous selection on
    // equality. Iterating backwards gives min_by the last matching entry.
    order(world)
        .iter()
        .rev()
        .filter_map(|e| {
            let p = lookup(world, e.value)?;
            if p.team == team || !bullet_stats(p.kind)?.hittable {
                return None;
            }
            let reach = range + e.size * 0.5;
            let dx = p.at.0 - at.0;
            let dy = p.at.1 - at.1;
            (dx.abs() < reach && dy.abs() < reach).then_some((dx * dx + dy * dy, e.value))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id)
}

#[cfg(test)]
mod tests;

/// Live units and player bodies in team-tree insertion order. A pilot
/// controlling another body has no extra core ship at their last position.
pub(super) fn opponents(
    world: &DynamicWorld,
    team: u8,
) -> impl Iterator<Item = Vec<nearby::Entry<(i32, bool)>>> {
    use crate::network::{combat::unit_hit_size, world::ControlledUnit};
    let mut teams = std::collections::BTreeMap::<u8, Vec<_>>::new();
    for id in world.active_unit_ids() {
        if let Some(u) = world
            .enemies
            .get(&id)
            .filter(|u| u.team != team && u.health > 0.)
        {
            teams.entry(u.team).or_default().push(nearby::Entry {
                x: u.x,
                y: u.y,
                size: unit_hit_size(u.unit_type),
                value: (id, false),
            });
        }
    }
    let mut players: Vec<_> = world
        .players
        .iter()
        .filter(|u| !u.dead && u.team != team && u.health > 0.)
        .map(|u| {
            (
                u.unit_id,
                u.x,
                u.y,
                u.team,
                crate::network::combat::avatar::core_ship_type(world, &u),
            )
        })
        .collect();
    players.sort_by_key(|p| p.0);
    for (id, x, y, team, kind) in players {
        if world
            .player_sessions
            .get(&id)
            .is_some_and(|s| s.controlled_unit != ControlledUnit::Core)
        {
            continue;
        }
        let size = unit_hit_size(kind);
        teams.entry(team).or_default().push(nearby::Entry {
            x,
            y,
            size,
            value: (id, true),
        });
    }

    teams.into_values()
}
