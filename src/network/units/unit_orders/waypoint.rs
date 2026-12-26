//! Command positions use the ordinary controller motion phase, including
//! on the tick that dequeues a waypoint. Velocity survives command changes.
use super::{advance_unit_order, ordered_unit_path};
use crate::{
    game::{angle_distance, arc_angle, content::unit_movement, unit_types::unit_stats},
    network::{
        combat::{enemy::world_to_tile, terrain_drag, unit_hit_size},
        units::{integrate_world_velocity, steering, unit_is_grounded},
        world::{DynamicWorld, EnemyUnit, UnitOrder},
    },
};

fn begin(world: &DynamicWorld, u: &mut EnemyUnit, dt: f32) {
    let drag = terrain_drag(world, u);
    integrate_world_velocity(world, u, dt, drag);
    steering::visuals(world, u, None, dt);
}

fn commit(world: &DynamicWorld, u: &EnemyUnit) {
    if let Some(mut live) = world.enemies.get_mut(&u.id) {
        (live.x, live.y) = (u.x, u.y);
        (live.velocity_x, live.velocity_y) = (u.velocity_x, u.velocity_y);
        live.rotation = u.rotation;
    }
}

pub(crate) fn idle(world: &DynamicWorld, u: &mut EnemyUnit, dt: f32) -> bool {
    if u.elevation < 0.09 && u.velocity_x == 0. && u.velocity_y == 0. {
        return false;
    }
    begin(world, u, dt);
    commit(world, u);
    true
}

fn at_goal(u: &EnemyUnit, goal: (f32, f32), exact: bool) -> bool {
    let (dx, dy) = (goal.0 - u.x, goal.1 - u.y);
    let distance2 = dx * dx + dy * dy;
    if exact {
        return distance2 < 1.;
    }
    let threshold = 5f32.max(unit_hit_size(u.unit_type) * 0.5);
    if distance2 < threshold * threshold {
        return true;
    }
    let Some(stats) = unit_stats(u.unit_type) else {
        return false;
    };
    if stats.omni_movement || stats.rotate_move_first || !unit_movement(u.unit_type).flying {
        return false;
    }
    let radius = (360. / stats.rotate_speed * stats.speed / std::f32::consts::TAU).min(50.);
    distance2 < radius * radius && angle_distance(arc_angle(dx, dy), u.rotation) > 60.
}

pub(super) fn follow(
    world: &DynamicWorld,
    snapshot: &EnemyUnit,
    order: &UnitOrder,
    goal: (f32, f32),
    dt: f32,
) {
    let mut u = snapshot.clone();
    begin(world, &mut u, dt);
    if steer(world, u, order, goal, dt) {
        advance_unit_order(world, snapshot.id);
    }
}

/// Cargo pickup takes place between velocity integration and the visual
/// update. A looping carrier may remain at a waypoint for multiple ticks.
pub(crate) fn cargo(world: &DynamicWorld, mut u: EnemyUnit, order: &UnitOrder, dt: f32) -> bool {
    steering::visuals(world, &mut u, None, dt);
    if let Some(goal) = order.target_x.zip(order.target_y) {
        return steer(world, u, order, goal, dt);
    }
    commit(world, &u);
    true
}

fn steer(
    world: &DynamicWorld,
    mut u: EnemyUnit,
    order: &UnitOrder,
    goal: (f32, f32),
    dt: f32,
) -> bool {
    let goal = crate::network::units::formation::destination(world, u.id, goal);
    let mut dest = goal;
    let mut moving = order.command != 9
        || (goal.0 - u.x) * (goal.0 - u.x) + (goal.1 - u.y) * (goal.1 - u.y) >= 100.;
    let mut arrive = order.queue.is_empty();
    if unit_is_grounded(u.elevation) && order.stances & (1 << 4) == 0 {
        let path = ordered_unit_path(world, &u, goal.0, goal.1);
        moving &= path.should_move;
        if moving {
            dest = (path.dest_x, path.dest_y);
        }
        let center = (
            world_to_tile(u.x) as f32 * 8.,
            world_to_tile(u.y) as f32 * 8.,
        );
        arrive &= (goal.0 - dest.0).abs() <= 4.1 && (goal.1 - dest.1).abs() <= 4.1;
        arrive |= (center.0 - dest.0).abs() <= 1e-6 && (center.1 - dest.1).abs() <= 1e-6;
    }
    if order.command == 9 {
        arrive = true;
    }
    if moving {
        steering::toward(
            world,
            &mut u,
            dest,
            steering::Approach {
                arrive,
                ..Default::default()
            },
            dt,
        );
    }
    if let Some(stats) = unit_stats(u.unit_type) {
        if u.elevation >= 0.09 && moving && (!stats.circle_target || stats.omni_movement) {
            let angle = arc_angle(goal.0 - u.x, goal.1 - u.y);
            steering::look(&mut u, angle, dt);
        } else if (stats.omni_movement || stats.mech)
            && u.velocity_x * u.velocity_x + u.velocity_y * u.velocity_y >= 0.01
        {
            let angle = arc_angle(u.velocity_x, u.velocity_y);
            steering::look(&mut u, angle, dt);
        }
    }
    commit(world, &u);
    at_goal(&u, goal, order.command == 7 && order.queue.is_empty())
}
