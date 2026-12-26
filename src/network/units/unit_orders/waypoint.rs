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
    if steer(world, u, order, goal, true, dt) {
        advance_unit_order(world, snapshot.id);
    }
}

/// Cargo pickup takes place between velocity integration and the visual
/// update. A looping carrier may remain at a waypoint for multiple ticks.
pub(crate) fn cargo(world: &DynamicWorld, mut u: EnemyUnit, order: &UnitOrder, dt: f32) -> bool {
    steering::visuals(world, &mut u, None, dt);
    if let Some(goal) = order.target_x.zip(order.target_y) {
        return steer(world, u, order, goal, true, dt);
    }
    commit(world, &u);
    true
}

fn steer(
    world: &DynamicWorld,
    mut u: EnemyUnit,
    order: &UnitOrder,
    goal: (f32, f32),
    can_move: bool,
    dt: f32,
) -> bool {
    let goal = if order.command == 5 {
        goal
    } else {
        crate::network::units::formation::destination(world, u.id, goal)
    };
    let mut dest = goal;
    let mut moving = can_move
        && (order.command != 9
            || (goal.0 - u.x) * (goal.0 - u.x) + (goal.1 - u.y) * (goal.1 - u.y) >= 100.);
    if order.command == 5 && (goal.0 - u.x) * (goal.0 - u.x) + (goal.1 - u.y) * (goal.1 - u.y) < 16.
    {
        moving = false;
    }
    let mut arrive = order.queue.is_empty();
    if unit_is_grounded(u.elevation) && order.stances & (1 << 4) == 0 {
        let path = ordered_unit_path(world, &u, goal.0, goal.1);
        moving &= path.should_move;
        // A new field is queued by the main thread. Even if the worker
        // finishes immediately, the requesting frame cannot consume it.
        if path.next.is_some() {
            let key = (world_to_tile(goal.0), world_to_tile(goal.1));
            let now = *world.game_state.simulation_time.read();
            let prev = world
                .game_state
                .extras
                .path_requests
                .insert(u.id, (key, now));
            moving &= prev.is_some_and(|(p, t)| p == key && now - t < 10.);
        }
        if moving {
            dest = (path.dest_x, path.dest_y);
            if path.next.is_some() {
                let grid = crate::network::combat::enemy::control_costs(
                    world,
                    crate::network::combat::enemy::NavigationClass::for_control(u.unit_type),
                    u.team,
                );
                let snapped = (
                    world_to_tile(goal.0) as f32 * 8.,
                    world_to_tile(goal.1) as f32 * 8.,
                );
                if (snapped.0 - u.x).abs() + (snapped.1 - u.y).abs() <= 240.
                    && super::control_ray(
                        world,
                        &grid.terrain,
                        (u.x, u.y),
                        snapped,
                        unit_hit_size(u.unit_type),
                        true,
                    )
                {
                    dest = snapped;
                }
            }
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

fn building(
    world: &DynamicWorld,
    (x, y): (f32, f32),
) -> Option<crate::network::world::DynamicTile> {
    let p = (world_to_tile(x) << 16) | (world_to_tile(y) & 0xffff);
    crate::network::buildings::construction::dynamic_at(world, p)
}

pub(crate) fn snap(world: &DynamicWorld, id: i32, team: u8) {
    let Some(point) = world
        .unit_orders
        .get(&id)
        .filter(|o| o.command == 5 && o.target_kind == 0)
        .and_then(|o| o.target_x.zip(o.target_y))
    else {
        return;
    };
    if let Some(t) = building(world, point).filter(|t| t.team == team) {
        let (x, y) =
            crate::network::buildings::construction::building_world_center(t.position, t.block);
        if let Some(mut o) = world
            .unit_orders
            .get_mut(&id)
            .filter(|o| o.command == 5 && o.target_x.zip(o.target_y) == Some(point))
        {
            o.target_x = Some(x);
            o.target_y = Some(y);
        }
    }
}

/// Closest open tile on the perimeter. Equal distances use the
/// counterclockwise angular ordering of the block's edge cells.
pub(super) fn edge(
    world: &DynamicWorld,
    u: &EnemyUnit,
    position: i32,
    block: i16,
) -> Option<(f32, f32)> {
    let n = i32::from(crate::game::content::block_size(block));
    let low = -(n - 1) / 2 - 1;
    let high = n / 2 + 1;
    let mut nearest = None;
    let mut key = (f32::INFINITY, f32::INFINITY);
    for j in low + 1..high {
        for (dx, dy) in [(j, low), (j, high), (low, j), (high, j)] {
            let x = ((position >> 16) + dx) as f32 * 8.;
            let y = (position as i16 as i32 + dy) as f32 * 8.;
            let distance = (u.x - x) * (u.x - x) + (u.y - y) * (u.y - y);
            let rank = (distance, arc_angle(dx as f32, dy as f32));
            if rank < key && crate::network::combat::collision_position_passable(world, u, x, y) {
                key = rank;
                nearest = Some((x, y));
            }
        }
    }
    nearest
}

pub(super) fn enter(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    snapshot: &EnemyUnit,
    order: &UnitOrder,
    dt: f32,
) {
    let mut u = snapshot.clone();
    let drag = terrain_drag(world, &u);
    integrate_world_velocity(world, &mut u, dt, drag);
    // At a named destination the controller uses the building selected
    // by the preceding update. Without a destination, buildOn is immediate.
    let targets = &world.game_state.extras.entry_targets;
    let t = order
        .target_x
        .zip(order.target_y)
        .and_then(|p| building(world, p));
    let ready = if let Some(b) = t.as_ref() {
        let key = (b.position, b.generation);
        targets.insert(u.id, key) == Some(key)
    } else {
        targets.remove(&u.id);
        order.target_x.is_none()
    };
    if ready && crate::network::economy::admit_commanded_unit(world, out, order, u.clone()) {
        return;
    }
    steering::visuals(world, &mut u, None, dt);
    let Some(mut point) = order.target_x.zip(order.target_y) else {
        commit(world, &u);
        return;
    };
    let centered = t.as_ref().is_some_and(|b| {
        let (x, y) =
            crate::network::buildings::construction::building_world_center(b.position, b.block);
        let radius = f32::from(crate::game::content::block_size(b.block)) * 4. * 0.9;
        (u.x - x) * (u.x - x) + (u.y - y) * (u.y - y) < radius * radius
            && unit_stats(u.unit_type).is_none_or(|s| !s.circle_target)
    });
    let accepts = t
        .as_ref()
        .is_some_and(|t| matches!(t.block,377..=383|386..=396|398..=405|408|409|417));
    if let Some(t) = t.filter(|t| {
        accepts
            && unit_is_grounded(u.elevation)
            && order.stances & (1 << 4) == 0
            && unit_stats(u.unit_type).is_some_and(|s| s.control_path_type != 2)
            && crate::game::content::building_check_solid(t.block, t.door_open)
    }) {
        if let Some(p) = edge(world, &u, t.position, t.block) {
            point = p;
        }
    }
    let id = u.id;
    if steer(world, u, order, point, !centered, dt) && !(order.queue.is_empty() && accepts) {
        advance_unit_order(world, id);
    }
}
