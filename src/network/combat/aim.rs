//! Aim at the mount pivot before turning the chassis. Each weapon predicts
//! with its own bullet speed, inheritance and target mask.
use super::mounts;
pub(crate) mod command;
use crate::compat_target::SimulationVersion;
use crate::game::{
    arc_angle,
    bullet_catalog::{bullet_collision, bullet_stats},
    mounts::{weapon_mounts, MountStats},
    unit_types::unit_stats,
};
use crate::network::{
    outbound::FrameEmit,
    world::{DynamicWorld, EnemyUnit},
};
use crate::state::weapons::Command;

type Point = (f32, f32);

#[derive(Clone, Copy, Debug)]
pub(crate) struct Target {
    pub point: Point,
    pub velocity: Point,
    pub radius: f32,
    pub flying: bool,
}

impl Target {
    pub fn position(x: f32, y: f32) -> Self {
        Self {
            point: (x, y),
            velocity: (0.0, 0.0),
            radius: 0.0,
            flying: false,
        }
    }
    pub fn building(world: &DynamicWorld, pos: i32, x: f32, y: f32) -> Self {
        let block = crate::network::buildings::construction::effective_block(world, pos);
        let radius = if block > 0 {
            f32::from(crate::game::content::block_size(block)) * 4.0
        } else if pos == world.core_position {
            12.0
        } else {
            0.0
        };
        Self {
            radius,
            ..Self::position(x, y)
        }
    }
    pub fn unit(u: &EnemyUnit) -> Self {
        let body = crate::game::content::unit_movement(u.unit_type);
        Self {
            point: (u.x, u.y),
            velocity: (u.velocity_x, u.velocity_y),
            radius: body.hit_size * 0.5,
            flying: body.flying || u.elevation >= 0.09,
        }
    }
    pub fn lookup(world: &DynamicWorld, id: i32) -> Option<Self> {
        let found = world
            .enemies
            .get(&id)
            .filter(|u| u.health > 0.0)
            .map(|u| Self::unit(&u));
        found.or_else(|| super::avatar::body(world, id).as_ref().map(Self::unit))
    }
    pub fn within(self, origin: Point, range: f32) -> bool {
        crate::game::within(
            origin.0,
            origin.1,
            self.point.0,
            self.point.1,
            range + self.radius,
        )
    }
}

/// Earliest strictly positive intersection with the projectile's expanding circle.
pub(crate) fn lead(source: Point, target: Point, velocity: Point, speed: f32) -> Point {
    let (dx, dy) = (target.0 - source.0, target.1 - source.1);
    let (vx, vy) = velocity;
    let a = vx * vx + vy * vy - speed * speed;
    if a.abs() < 1e-6 {
        return target;
    }
    let b = 2.0 * (vx * dx + vy * dy);
    let c = dx * dx + dy * dy;
    let disc = b * b - 4.0 * a * c;
    if disc < 0.0 {
        return target;
    }
    let root = disc.sqrt();
    let first = (-b - root) / (2.0 * a);
    let second = (-b + root) / (2.0 * a);
    let mut time = first.min(second);
    if time < 0.0 {
        time = first.max(second);
    }
    if time > 0.0 && time.is_finite() {
        (target.0 + vx * time, target.1 + vy * time)
    } else {
        target
    }
}

pub(crate) fn predict(
    version: SimulationVersion,
    unit: &EnemyUnit,
    target: Target,
    bullet: i16,
) -> Point {
    let Some(b) = bullet_stats(bullet) else {
        return target.point;
    };
    if version == SimulationVersion::Current && (b.follow_aim_speed > 0.0 || b.speed < 0.01) {
        return target.point;
    }
    let (mut x, mut y) = target.velocity;
    if b.keep_velocity {
        x -= unit.velocity_x;
        y -= unit.velocity_y;
    }
    lead((unit.x, unit.y), target.point, (x, y), b.speed)
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Orders {
    pub target: Option<Target>,
    /// LogicAI can aim at a point or at a specific body regardless of the weapon's mask.
    pub logic: bool,
    pub shoot: bool,
    /// Hold-fire still allows the mount to rotate and track.
    pub hold: bool,
}

impl Orders {
    pub fn attack(target: Target) -> Self {
        Self {
            target: Some(target),
            shoot: true,
            ..Self::default()
        }
    }

    fn command(self, world: &DynamicWorld, unit: &EnemyUnit, w: &MountStats) -> Option<Command> {
        let target = self.target?;
        let stats = unit_stats(unit.unit_type)?;
        if !w.ai_controllable || w.no_attack {
            return None;
        }
        let collision = bullet_collision(w.bullet);
        if !self.logic
            && !stats.single_target
            && !(if target.flying {
                collision.air
            } else {
                collision.ground
            })
        {
            return None;
        }
        let at = mounts::axis(unit, w);
        let in_range = target.within(at, w.range);
        let bombing = stats.auto_drop_bombs
            && !target.flying
            && target.within((unit.x, unit.y), super::unit_hit_size(unit.unit_type) * 0.5);
        let rotate = self.shoot && (in_range || bombing);
        Some(Command {
            aim: predict(world.game_state.simulation_version, unit, target, w.bullet),
            rotate,
            shoot: rotate && !self.hold,
        })
    }
}

#[derive(Default, Debug)]
pub(crate) struct Result {
    pub changed: bool,
    pub shooting: bool,
}

pub(crate) fn drive(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    unit: &EnemyUnit,
    order: Orders,
    delta: f32,
) -> Result {
    control(world, out, unit, unit, order, delta)
}

fn control(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    unit: &EnemyUnit,
    body: &EnemyUnit,
    order: Orders,
    delta: f32,
) -> Result {
    use crate::network::units::StatusContainer;
    let Some(stats) = unit_stats(unit.unit_type) else {
        return Result::default();
    };
    let weapons = weapon_mounts(unit.unit_type);
    let Some(first) = weapons.first() else {
        return Result::default();
    };
    if order.target.is_none() && !world.game_state.extras.weapons.contains_key(&unit.id) {
        return Result::default();
    }
    let mut shooter = body.clone();
    let first_aim = order.command(world, unit, first);
    let turn = order.target.is_some_and(|t| {
        if order.logic {
            order.shoot && stats.omni_movement && !first.ignore_rotation
        } else {
            (stats.omni_movement || stats.mech)
                && !stats.circle_target
                && stats.face_target
                && t.within((unit.x, unit.y), stats.max_range)
        }
    });
    if let Some(cmd) = first_aim.filter(|_| turn) {
        let angle = arc_angle(cmd.aim.0 - unit.x, cmd.aim.1 - unit.y);
        let amount = stats.rotate_speed * delta * unit.status_aggregate().speed;
        shooter.rotation = mounts::turn(unit.rotation, angle, amount);
        if let Some(mut current) = world.enemies.get_mut(&unit.id) {
            current.rotation = shooter.rotation;
        }
    }
    let mut shooting = false;
    let mut aim = None;
    let changed = mounts::update_with(
        world,
        out,
        &shooter,
        delta,
        (unit.velocity_x, unit.velocity_y),
        |w, m| {
            if let Some(cmd) = order.command(world, unit, w) {
                m.idle = 0.0;
                if cmd.rotate {
                    aim = Some(cmd.aim);
                }
                shooting |= cmd.shoot;
                cmd
            } else {
                m.idle += delta;
                let rotate = m.idle >= 300.0 && (m.rotation - w.base_rotation).abs() > 0.01;
                let aim = if rotate {
                    let (x, y) = mounts::axis(unit, w);
                    let (dx, dy) =
                        crate::game::offset_degrees(unit.rotation + w.base_rotation, 5.0);
                    (x + dx, y + dy)
                } else {
                    m.command.aim
                };
                Command {
                    shoot: false,
                    rotate,
                    aim,
                }
            }
        },
    );
    if let Some(aim) = aim.or_else(|| first_aim.map(|c| c.aim)) {
        world.weapon_aims.insert((false, unit.id), aim);
    }
    Result { changed, shooting }
}

pub(crate) fn pointer(unit: &EnemyUnit, point: Point) -> Point {
    let (dx, dy) = (point.0 - unit.x, point.1 - unit.y);
    let distance = (dx * dx + dy * dy).sqrt();
    let min = unit_stats(unit.unit_type).map_or(0.0, |s| s.aim_dst);
    if distance > 0.0 && distance < min {
        let scale = min / distance;
        (unit.x + dx * scale, unit.y + dy * scale)
    } else {
        point
    }
}

/// Select an enemy body by content priority and hitbox-adjusted distance.
/// Possession exposes the controlled body only once.
pub(crate) fn acquire(world: &DynamicWorld, unit: &EnemyUnit) -> Option<Target> {
    let stats = unit_stats(unit.unit_type)?;
    acquire_at(
        world,
        unit.team,
        (unit.x, unit.y),
        stats.max_range,
        stats.target_air,
        stats.target_ground,
    )
    .map(|(_, t)| t)
}

pub(super) fn acquire_at(
    world: &DynamicWorld,
    team: u8,
    at: Point,
    range: f32,
    air: bool,
    ground: bool,
) -> Option<(i32, Target)> {
    if range <= 0.0 {
        return None;
    }
    let mut best: Option<(f32, f32, i32, Target)> = None;
    let mut consider = |other: &EnemyUnit| {
        if other.team == team || other.team == 0 || other.health <= 0.0 {
            return;
        }
        if unit_stats(other.unit_type).is_none_or(|s| {
            !(s.targetable || s.vulnerable_with_payloads && !other.payloads.is_empty())
        }) {
            return;
        }
        let t = Target::unit(other);
        if !(if t.flying { air } else { ground }) {
            return;
        }
        let (dx, dy) = (other.x - at.0, other.y - at.1);
        let d2 = dx * dx + dy * dy - (t.radius * 2.0).powi(2);
        if d2 >= range * range || dx.abs() >= range + t.radius || dy.abs() >= range + t.radius {
            return;
        }
        let priority = crate::game::unit_types::unit_target_priority(other.unit_type);
        if best.is_none_or(|(prev, d, id, _)| {
            priority > prev || (priority == prev && (d2, other.id) < (d, id))
        }) {
            best = Some((priority, d2, other.id, t));
        }
    };
    for candidate in world.enemies.iter() {
        consider(&candidate);
    }
    if air {
        let ids: Vec<_> = world
            .players
            .iter()
            .filter(|p| !p.dead && p.team != team)
            .map(|p| p.unit_id)
            .collect();
        for id in ids {
            if let Some(body) = super::avatar::body(world, id) {
                consider(&body);
            }
        }
    }
    best.map(|(_, _, id, t)| (id, t))
}

/// Flying attack runs accelerate along the current heading while the body
/// turns. Inside the turn radius the pilot continues past the target.
pub(crate) fn attack_run(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    mut unit: EnemyUnit,
    target: Target,
    delta: f32,
) {
    use crate::game::{arc_cos, arc_sin};
    use crate::network::units::{
        integrate_unit_velocity, logic_move_at, update_flight_wobble, StatusContainer,
    };
    let Some(stats) = unit_stats(unit.unit_type) else {
        return;
    };
    let kind = unit.unit_type;
    let id = unit.id;
    let here = (unit.x, unit.y);
    let weapons = &world.game_state.extras.weapons;
    let (last, mut away) = weapons
        .get(&id)
        .filter(|w| w.kind == kind)
        .map_or((None, false), |w| (w.last_position, w.turning_away));
    let last = last.unwrap_or(here);
    integrate_unit_velocity(&mut unit, kind, delta);
    update_flight_wobble(&mut unit, *world.game_state.simulation_time.read(), delta);
    let vel_angle = arc_angle(unit.velocity_x, unit.velocity_y);
    let turn_speed = stats.rotate_speed * delta * unit.status_aggregate().speed;
    if stats.omni_movement
        && unit.velocity_x * unit.velocity_x + unit.velocity_y * unit.velocity_y >= 0.01
    {
        unit.rotation = mounts::turn(unit.rotation, vel_angle, turn_speed);
    }
    // Predict reads the last completed position delta. The subsequent
    // projectile inherits the velocity produced by this update.
    let mut view = unit.clone();
    if delta > 0.0 {
        view.velocity_x = (here.0 - last.0) / delta;
        view.velocity_y = (here.1 - last.1) / delta;
    }
    let dx = target.point.0 - unit.x;
    let dy = target.point.1 - unit.y;
    let len = (dx * dx + dy * dy).sqrt();
    let direct = arc_angle(dx, dy);
    let mut travel = direct;
    if target.flying && away {
        travel = arc_angle(-dx, -dy);
        if len >= stats.circle_target_radius * 0.5 + target.radius * 2.0 {
            away = false;
        }
    } else {
        if target.flying && len < target.radius * 2.0 + 30.0 {
            away = true;
        }
        if mounts::angle_distance(direct, unit.rotation) > 70.0 && len < stats.circle_target_radius
        {
            travel = vel_angle;
        } else if stats.omni_movement {
            travel = mounts::turn(vel_angle, direct, 6.0);
        }
    }
    let speed = stats.speed * unit.status_aggregate().speed;
    let angle = travel.to_radians();
    let (mut vx, mut vy) = if travel == direct && !stats.omni_movement {
        (dx, dy)
    } else {
        (arc_cos(angle) * len, arc_sin(angle) * len)
    };
    let len2 = vx * vx + vy * vy;
    if len2 > 0.0 {
        let scale = (speed * speed / len2).sqrt();
        vx *= scale;
        vy *= scale;
        if stats.omni_movement {
            logic_move_at(&mut unit, vx, vy, delta);
        } else {
            let a = unit.rotation.to_radians();
            let desired = (vx * vx + vy * vy).sqrt();
            logic_move_at(&mut unit, arc_cos(a) * desired, arc_sin(a) * desired, delta);
            unit.rotation = mounts::turn(unit.rotation, arc_angle(vx, vy), turn_speed);
        }
    }
    world.enemies.insert(id, unit.clone());
    control(world, out, &view, &unit, Orders::attack(target), delta);
    if let Some(mut state) = weapons.get_mut(&id) {
        state.last_position = Some(here);
        state.turning_away = away;
    }
}
