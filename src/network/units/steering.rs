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

pub(crate) fn scale((x, y): Point, magnitude: f32) -> Point {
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
    flight_visuals(u, mine, *world.game_state.simulation_time.read(), dt);
}

pub(super) fn flight_visuals(u: &mut EnemyUnit, mine: Option<i32>, now: f32, dt: f32) {
    if u.elevation < 0.09 {
        return;
    }
    update_flight_wobble(u, now, dt);
    face_preferred(u, mine, dt);
}

pub(super) fn face_preferred(u: &mut EnemyUnit, mine: Option<i32>, dt: f32) {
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

pub(crate) fn apply(world: &DynamicWorld, u: &mut EnemyUnit, vec: Point, dt: f32) {
    if !vec.0.is_finite() || !vec.1.is_finite() || vec == (0., 0.) {
        return;
    }
    walked(world, u);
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
    toward(
        world,
        u,
        target,
        Approach {
            radius,
            smooth,
            keep,
            arrive: false,
        },
        dt,
    )
}

#[derive(Default)]
pub(crate) struct Approach {
    pub radius: f32,
    pub smooth: f32,
    pub keep: bool,
    pub arrive: bool,
}

fn limit(v: Point, magnitude: f32) -> Point {
    if v.0 * v.0 + v.1 * v.1 > magnitude * magnitude {
        scale(v, magnitude)
    } else {
        v
    }
}

/// Brake against the velocity that survived drag. A unit that cannot
/// strafe or turn in place needs a separate impulse along the braking
/// vector so the course adjustment doesn't make it face backwards.
pub(crate) fn toward(
    world: &DynamicWorld,
    u: &mut EnemyUnit,
    target: Point,
    options: Approach,
    dt: f32,
) {
    let Approach {
        radius,
        smooth,
        keep,
        arrive,
    } = options;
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
    let speed = terrain_speed(world, u) * stretch;
    let mut vec = scale((dx, dy), speed);
    if arrive && stretch > 0. {
        if let Some(stats) = unit_stats(u.unit_type).filter(|s| s.accel > 0.) {
            let coast = (
                -u.velocity_x / stats.accel * 2. + dx,
                -u.velocity_y / stats.accel * 2. + dy,
            );
            if stats.omni_movement || stats.rotate_move_first {
                vec = limit((vec.0 + coast.0, vec.1 + coast.1), speed);
            } else {
                let brake = limit(coast, speed);
                logic_move_at(u, brake.0, brake.1, dt);
            }
        }
    }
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
    apply(world, u, vec, dt);
}

pub(crate) fn circle(world: &DynamicWorld, u: &mut EnemyUnit, origin: Point, radius: f32, dt: f32) {
    let (dx, dy) = (origin.0 - u.x, origin.1 - u.y);
    let length = (dx * dx + dy * dy).sqrt();
    let direction = if length < radius {
        rotate((dx, dy), (radius - length) / radius * 180.)
    } else {
        (dx, dy)
    };
    apply(world, u, scale(direction, terrain_speed(world, u)), dt);
}

/// The mech component starts facing east before the turret receives its aim.
pub(crate) fn initial_base(kind: i16) -> Option<f32> {
    unit_stats(kind).filter(|s| s.mech).map(|_| 0.)
}

/// Remember only deliberate movement. A conveyor, push or knockback can
/// displace a stationary unit without changing the direction of its feet.
pub(crate) fn walked(world: &DynamicWorld, u: &EnemyUnit) {
    if !unit_stats(u.unit_type).is_some_and(|s| s.mech || s.tank) {
        return;
    }
    // A player or processor can start driving before the first physics
    // sample. Record that input even if the hull never moved.
    world
        .game_state
        .extras
        .unit_motion
        .lock()
        .entry(u.id)
        .or_insert(crate::state::game_state::MotionSample {
            position: (u.x, u.y),
            delta: (0., 0.),
            walked: false,
            previous_walk: false,
            splash_distance: 0.,
            splash_sampled: false,
        })
        .walked = true;
}

pub(super) fn step_legs(u: &mut EnemyUnit, (dx, dy): Point, dt: f32) {
    let Some(stats) = unit_stats(u.unit_type).filter(|s| s.mech && s.speed > 0.) else {
        return;
    };
    if dt <= 0. {
        return;
    }
    let ratio = ((dx * dx + dy * dy).sqrt() / stats.speed / dt).clamp(0., 1.);
    let base = u.mech_base_rotation.get_or_insert(u.rotation);
    *base = turn(
        *base,
        arc_angle(dx, dy),
        stats.base_rotate_speed * ratio * dt,
    );
}
