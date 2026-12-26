//! Terrain contact during Unit.move. The tile hitbox is at most 7.8 wide,
//! so the only possible intersections lie in the surrounding 3x3 tiles.
use crate::{
    game::{content::unit_movement, unit_types::unit_stats},
    network::{
        combat::{collision_position_passable, unit_combat::unit_hit_size, world_to_tile},
        world::{DynamicWorld, EnemyUnit},
    },
};

fn resolve(
    world: &DynamicWorld,
    unit: &EnemyUnit,
    size: f32,
    mut x: f32,
    mut y: f32,
) -> (f32, f32) {
    let half = size * 0.5;
    let ix = world_to_tile(x + half);
    let iy = world_to_tile(y + half);
    for col in ix.saturating_sub(1)..=ix.saturating_add(1) {
        for row in iy.saturating_sub(1)..=iy.saturating_add(1) {
            let (cx, cy) = (col as f32 * 8., row as f32 * 8.);
            if x >= cx + 4.
                || x + size <= cx - 4.
                || y >= cy + 4.
                || y + size <= cy - 4.
                || collision_position_passable(world, unit, cx, cy)
            {
                continue;
            }
            let (dx, dy) = (x + half - cx, y + half - cy);
            let (ox, oy) = (half + 4. - dx.abs(), half + 4. - dy.abs());
            if ox <= 0. || oy <= 0. {
                continue;
            }
            if ox < oy {
                x += if dx < 0. { -ox } else { ox }
            } else {
                y += if dy < 0. { -oy } else { oy }
            }
        }
    }
    (x, y)
}

/// Sweep each axis in one-unit steps, even when the other component is
/// zero. The displacement of the translated hitbox determines the result.
pub(crate) fn slide(world: &DynamicWorld, unit: &EnemyUnit, dx: f32, dy: f32) -> (f32, f32) {
    let (mut x, mut y) = (unit.x, unit.y);
    if !dx.is_finite() || !dy.is_finite() {
        return (x, y);
    }
    if unit_stats(unit.unit_type).is_none_or(|s| !s.ground_solidity)
        || (unit.elevation >= 0.09 && !unit_movement(unit.unit_type).allow_leg_step)
    {
        return (x + dx, y + dy);
    }
    if dx.abs() < 0.0001 && dy.abs() < 0.0001 {
        return (x, y);
    }
    let size = (unit_hit_size(unit.unit_type) * 0.66).min(7.8);
    let half = size * 0.5;
    for (horizontal, delta) in [(true, dx), (false, dy)] {
        let mut remaining = delta.clamp(-1000., 1000.);
        loop {
            let step = remaining.clamp(-1., 1.);
            let (sx, sy) = (x - half, y - half);
            let (ex, ey) = if horizontal {
                (sx + step, sy)
            } else {
                (sx, sy + step)
            };
            let (nx, ny) = resolve(world, unit, size, ex, ey);
            x += nx - sx;
            y += ny - sy;
            remaining -= step;
            if remaining == 0. {
                break;
            }
        }
    }
    (x, y)
}

/// The displacement used by arc shields and mech legs is the difference
/// between physics samples. A velocity cannot capture slides or pushes.
pub(crate) fn sample_motion(world: &DynamicWorld, dt: f32) {
    let now = world
        .enemies
        .iter()
        .map(|u| (u.id, (u.x, u.y)))
        .chain(
            world
                .players
                .iter()
                .filter(|p| !p.dead)
                .map(|p| (p.unit_id, (p.x, p.y))),
        )
        .collect::<Vec<_>>();
    let mut steps = Vec::new();
    let mut samples = world.game_state.extras.unit_motion.lock();
    let prior = std::mem::take(&mut *samples);
    samples.reserve(now.len());
    for (id, (x, y)) in now {
        let last = prior.get(&id).map_or((x, y), |s| s.position);
        let delta = (x - last.0, y - last.1);
        if prior.get(&id).is_some_and(|sample| sample.walked) {
            steps.push((id, delta));
        }
        samples.insert(
            id,
            crate::state::game_state::MotionSample {
                position: (x, y),
                delta,
                walked: false,
                previous_walk: prior.get(&id).is_some_and(|s| s.walked),
                splash_distance: prior.get(&id).map_or(0., |s| s.splash_distance),
                splash_sampled: false,
            },
        );
    }
    drop(samples);
    for (id, delta) in steps {
        if let Some(mut u) = world.enemies.get_mut(&id) {
            super::steering::step_legs(&mut u, delta, dt);
        }
    }
}

pub(crate) fn displacement(world: &DynamicWorld, id: i32) -> (f32, f32) {
    world
        .game_state
        .extras
        .unit_motion
        .lock()
        .get(&id)
        .map_or((0., 0.), |s| s.delta)
}
