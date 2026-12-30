//! Command positions use the ordinary controller motion phase, including
//! on the tick that dequeues a waypoint. Velocity survives command changes.
use crate::{
    game::{angle_distance, arc_angle, content::unit_movement, unit_types::unit_stats},
    network::{
        combat::{enemy::world_to_tile, terrain_drag, unit_hit_size},
        units::{integrate_world_velocity, steering, unit_is_grounded},
        world::{DynamicWorld, EnemyUnit, UnitOrder},
    },
};

pub(crate) fn begin(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    u: &mut EnemyUnit,
    dt: f32,
) {
    let drag = terrain_drag(world, u);
    integrate_world_velocity(world, out, u, dt, drag);
    steering::visuals(world, u, None, dt);
}

pub(crate) fn commit(world: &DynamicWorld, u: &EnemyUnit) {
    if let Some(mut live) = world.enemies.get_mut(&u.id) {
        (live.x, live.y) = (u.x, u.y);
        (live.velocity_x, live.velocity_y) = (u.velocity_x, u.velocity_y);
        live.rotation = u.rotation;
        live.elevation = u.elevation;
    }
}

#[cfg(test)]
pub(crate) fn idle(world: &DynamicWorld, u: &mut EnemyUnit, dt: f32) -> bool {
    if u.elevation < 0.09 && u.velocity_x == 0. && u.velocity_y == 0. {
        return false;
    }
    begin(world, &crate::network::outbound::NOOP, u, dt);
    commit(world, u);
    true
}

pub(crate) fn at_goal(u: &EnemyUnit, goal: (f32, f32), exact: bool) -> bool {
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

pub(crate) fn route(
    world: &DynamicWorld,
    u: &EnemyUnit,
    order: &UnitOrder,
    goal: (f32, f32),
    shared: (f32, f32),
    mut moving: bool,
) -> ((f32, f32), bool, bool, bool) {
    let mut dest = goal;
    let mut unreachable = false;
    let mut arrive = order.queue.is_empty();
    if unit_is_grounded(u.elevation) && order.stances & (1 << 4) == 0 {
        let path = super::flow::request(world, u, goal, shared);
        unreachable = path.unreachable;
        moving &= path.should_move;
        if path.should_move {
            dest = (path.dest_x, path.dest_y);
            if let Some((x, y)) = path.next.filter(|_| {
                unit_movement(u.unit_type).naval
                    && world_to_tile(dest.0) == world_to_tile(u.x)
                    && world_to_tile(dest.1) == world_to_tile(u.y)
            }) {
                moving &= crate::network::combat::collision_position_passable(
                    world,
                    u,
                    x as f32 * 8.,
                    y as f32 * 8.,
                );
            }
        }
        let center = (
            world_to_tile(u.x) as f32 * 8.,
            world_to_tile(u.y) as f32 * 8.,
        );
        arrive &= (goal.0 - dest.0).abs() <= 4.1 && (goal.1 - dest.1).abs() <= 4.1;
        arrive |= (center.0 - dest.0).abs() <= 1e-6 && (center.1 - dest.1).abs() <= 1e-6;
    }
    (dest, moving, arrive, unreachable)
}

fn near_center(u: &EnemyUnit, position: i32, block: i16) -> bool {
    let (x, y) = crate::network::buildings::construction::building_world_center(position, block);
    let radius = f32::from(crate::game::content::block_size(block)) * 4. * 0.9;
    crate::game::within(u.x, u.y, x, y, radius)
}

/// A move command can point inside a building without targeting that
/// building for attack. Check the original position, before adding any
/// formation offset. The unit coasts here even if the waypoint is farther
/// away than the completion threshold.
pub(crate) fn over_building(world: &DynamicWorld, u: &EnemyUnit, (x, y): (f32, f32)) -> bool {
    let cell = (world_to_tile(x) << 16) | (world_to_tile(y) & 0xffff);
    crate::network::buildings::construction::project_at(world, cell, |t| (t.position, t.block))
        .or_else(|| {
            crate::network::combat::enemy::base_building_at(world, cell)
                .map(|b| (b.position, b.block))
        })
        .is_some_and(|(pos, block)| {
            crate::game::content::block_stats(block).has_building && near_center(u, pos, block)
        })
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
pub(crate) fn edge(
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

/// Integrate once for every command, including transport. Returning true
/// means the hull has entered the building and has no more updates.
pub(crate) fn prepare(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    u: &mut EnemyUnit,
    order: &mut UnitOrder,
    dt: f32,
) -> bool {
    let drag = terrain_drag(world, u);
    integrate_world_velocity(world, out, u, dt, drag);
    match order.command {
        5 if enter(world, out, u, order) => return true,
        6..=9 => crate::network::simulation::payloads::handle_payload(world, out, u, order, dt),
        _ => {}
    }
    steering::visuals(world, u, None, dt);
    false
}

fn enter(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    u: &EnemyUnit,
    order: &UnitOrder,
) -> bool {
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
    ready && crate::network::economy::admit_commanded_unit(world, out, order, u.clone())
}

/// Approach a solid receiver from the nearest usable edge. Keep the
/// controller waiting at a full destination until it can admit the hull.
pub(crate) fn receiver(
    world: &DynamicWorld,
    u: &EnemyUnit,
    order: &UnitOrder,
    mut point: (f32, f32),
) -> ((f32, f32), bool, bool) {
    let t = building(world, point);
    let centered = t.as_ref().is_some_and(|b| {
        near_center(u, b.position, b.block)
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
            && t.check_solid()
    }) {
        if let Some(p) = edge(world, u, t.position, t.block) {
            point = p;
        }
    }
    (point, centered, accepts)
}
