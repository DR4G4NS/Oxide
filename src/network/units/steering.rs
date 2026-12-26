//! Controller motion after the position, drag and mining passes. Steering
//! sets next tick's velocity, leaving the current position available to rays.
use super::{
    control::{logic_move_at, logic_rotate_move, update_flight_wobble},
    StatusContainer,
};
use crate::{
    game::{angle_distance, arc_angle, arc_cos, arc_sin, turn, unit_types::unit_stats},
    network::{
        combat::terrain_speed,
        world::{DynamicWorld, EnemyUnit},
    },
};

type Point = (f32, f32);

fn rotate((x, y): Point, angle: f32) -> Point {
    let radians = angle.to_radians();
    let (sin, cos) = (arc_sin(radians), arc_cos(radians));
    (x * cos - y * sin, x * sin + y * cos)
}

fn scale((x, y): Point, magnitude: f32) -> Point {
    let length2 = x * x + y * y;
    if length2 == 0. {
        return (0., 0.);
    }
    let ratio = (magnitude * magnitude / length2).sqrt();
    (x * ratio, y * ratio)
}

pub(crate) fn look(u: &mut EnemyUnit, target: f32, dt: f32) {
    if let Some(stats) = unit_stats(u.unit_type) {
        u.rotation = turn(
            u.rotation,
            target,
            stats.rotate_speed * dt * u.status_aggregate().speed,
        );
    }
}

pub(crate) fn visuals(world: &DynamicWorld, u: &mut EnemyUnit, mine: Option<i32>, dt: f32) {
    if u.elevation < 0.09 {
        return;
    }
    update_flight_wobble(u, *world.game_state.simulation_time.read(), dt);
    let preferred = if let Some(p) = mine {
        arc_angle((p >> 16) as f32 * 8. - u.x, p as i16 as f32 * 8. - u.y)
    } else if u.velocity_x * u.velocity_x + u.velocity_y * u.velocity_y >= 0.01
        && unit_stats(u.unit_type).is_some_and(|s| s.omni_movement)
    {
        arc_angle(u.velocity_x, u.velocity_y)
    } else {
        u.rotation
    };
    look(u, preferred, dt);
}

fn apply(u: &mut EnemyUnit, vec: Point, dt: f32) {
    if !vec.0.is_finite() || !vec.1.is_finite() || vec == (0., 0.) {
        return;
    }
    if unit_stats(u.unit_type).is_none_or(|s| s.omni_movement) {
        logic_move_at(u, vec.0, vec.1, dt);
    } else {
        logic_rotate_move(u, vec.0, vec.1, dt);
    }
}

pub(crate) fn approach(
    world: &DynamicWorld,
    u: &mut EnemyUnit,
    target: Point,
    radius: f32,
    smooth: f32,
    keep: bool,
    dt: f32,
) {
    let dx = target.0 - u.x;
    let dy = target.1 - u.y;
    let distance = (dx * dx + dy * dy).sqrt();
    let stretch = if radius <= 0.001 {
        1.
    } else {
        ((distance - radius) / smooth).clamp(-1., 1.)
    };
    if stretch < 0. && (!keep || stretch >= -0.5) {
        return;
    }
    let mut vec = scale((dx, dy), terrain_speed(world, u) * stretch);
    if stretch < 0. {
        vec = rotate(vec, 180.);
    }
    if vec != (0., 0.)
        && unit_stats(u.unit_type).is_some_and(|s| !s.omni_movement && s.rotate_move_first)
    {
        let angle = arc_angle(vec.0, vec.1);
        look(u, angle, dt);
        if angle_distance(angle, u.rotation) > 3. {
            return;
        }
    }
    apply(u, vec, dt);
}

pub(crate) fn circle(world: &DynamicWorld, u: &mut EnemyUnit, origin: Point, radius: f32, dt: f32) {
    let (dx, dy) = (origin.0 - u.x, origin.1 - u.y);
    let length = (dx * dx + dy * dy).sqrt();
    let direction = if length < radius {
        rotate((dx, dy), (radius - length) / radius * 180.)
    } else {
        (dx, dy)
    };
    apply(u, scale(direction, terrain_speed(world, u)), dt);
}
