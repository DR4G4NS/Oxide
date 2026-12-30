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
    world::{DynamicWorld, EnemyUnit, SessionPlayer},
};
use crate::state::weapons::Command;

type Point = (f32, f32);

/// The unit-level aim is latched by its controller. Each mount may have a
/// separate target. A newly added body has not chosen either one yet.
pub(crate) fn focus(world: &DynamicWorld, id: i32, controller: Option<&SessionPlayer>) -> Point {
    if let Some(player) = controller {
        if crate::network::units::interpolation::awaiting_input(world, player) {
            return (0., 0.);
        }
        return player
            .weapon_aim
            .unwrap_or((player.mouse_x, player.mouse_y));
    }
    world
        .weapon_aims
        .get(&(false, id))
        .map_or((0., 0.), |point| *point)
}

/// Firing exposes the unit to other teams even outside the current field.
/// Use the same trigger reported in the synchronized weapon state.
pub(crate) fn firing(
    world: &DynamicWorld,
    u: &EnemyUnit,
    controller: Option<&SessionPlayer>,
) -> bool {
    if let Some(player) = controller {
        return player.shooting
            && !crate::network::units::interpolation::awaiting_input(world, player);
    }
    if let Some(c) = world.game_state.extras.logic_controls.get(&u.id) {
        return c.shooting;
    }
    if u.restored_activity
        .as_ref()
        .is_some_and(|activity| activity.shooting)
    {
        return true;
    }
    world
        .game_state
        .extras
        .weapons
        .get(&u.id)
        .filter(|w| w.kind == u.unit_type)
        .is_some_and(|w| {
            // Repair beams and point defense run independently of
            // AIController. They cannot reveal the chassis in fog.
            w.mounts
                .iter()
                .zip(weapon_mounts(w.kind))
                .any(|(m, spec)| spec.controllable && m.command.shoot)
        })
}

pub(crate) use crate::state::weapons::Target;

impl Target {
    pub fn flying(self) -> bool {
        crate::network::units::unit_is_flying(self.elevation)
    }
    pub fn matches(self, air: bool, ground: bool) -> bool {
        crate::network::units::unit_check_target(self.elevation, air, ground)
    }
    pub fn position(x: f32, y: f32) -> Self {
        Self {
            point: (x, y),
            velocity: (0.0, 0.0),
            radius: 0.0,
            elevation: 0.,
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
        Self {
            point: (u.x, u.y),
            velocity: (u.velocity_x, u.velocity_y),
            radius: u.hit_size() * 0.5,
            elevation: u.elevation,
        }
    }
    pub fn lookup(world: &DynamicWorld, id: i32) -> Option<Self> {
        let found = world
            .enemies
            .get(&id)
            .filter(|u| u.health > 0.0)
            .map(|u| Self::unit(&u));
        found
            .or_else(|| super::avatar::body(world, id).as_ref().map(Self::unit))
            .or_else(|| world.restored_flight_target(id).as_ref().map(Self::unit))
    }
    /// LogicAI holds the raw displacement across orders and even after
    /// removal. Only the subsequent intercept divides by the current delta.
    pub(crate) fn sample_unit(world: &DynamicWorld, id: i32) -> Option<Self> {
        let mut target = Self::lookup(world, id)?;
        if let Some(step) = crate::network::units::collision::last_step(world, id) {
            target.velocity = step;
        }
        Some(target)
    }
    pub(crate) fn sample_bullet(world: &DynamicWorld, id: i32) -> Option<Self> {
        let (motion, _) = crate::state::destruction::BulletSample::read(world, id)?;
        Some(Self::from_bullet(motion))
    }
    fn from_bullet(motion: crate::state::destruction::BulletSample) -> Self {
        Self {
            point: (motion.x, motion.y),
            velocity: motion.delta,
            radius: motion
                .kind
                .map_or(0., |kind| bullet_collision(kind).hit_size * 0.5),
            elevation: 0.,
        }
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

/// Predict once from the displacement sampled at the start of the
/// current turn. A processor can ask for this point between gun updates.
pub(crate) fn turret_position(
    origin: Point,
    target: Target,
    s: &crate::game::turrets::TurretStats,
    bullet: i16,
    delta: f32,
) -> Option<Point> {
    let speed = bullet_stats(bullet)?.speed;
    let mut point = target.point;
    if s.predict && speed >= 0.01 && delta > 0. {
        let shift = if s.accurate_delay && !s.turn_charging {
            s.charge / delta
        } else {
            0.0
        };
        let offset = (
            point.0 + target.velocity.0 * shift,
            point.1 + target.velocity.1 * shift,
        );
        point = lead(
            origin,
            offset,
            (target.velocity.0 / delta, target.velocity.1 / delta),
            speed,
        );
        if point == (0.0, 0.0) {
            point = target.point;
        }
    }
    Some(point)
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
    predict_step(
        version,
        unit,
        target,
        bullet,
        ((unit.velocity_x, unit.velocity_y), 1.),
    )
}

fn predict_step(
    version: SimulationVersion,
    unit: &EnemyUnit,
    target: Target,
    bullet: i16,
    (source, dt): (Point, f32),
) -> Point {
    let Some(b) = bullet_stats(bullet) else {
        return target.point;
    };
    if version == SimulationVersion::Current && (b.follow_aim_speed > 0.0 || b.speed < 0.01) {
        return target.point;
    }
    let (mut x, mut y) = target.velocity;
    if b.keep_velocity {
        x -= source.0;
        y -= source.1;
    }
    lead((unit.x, unit.y), target.point, (x / dt, y / dt), b.speed)
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Orders {
    pub target: Option<Target>,
    /// LogicAI can aim at a point or at a specific body regardless of the weapon's mask.
    pub logic: Option<LogicOrder>,
    /// A boosting LogicAI still looks at its target with the trigger held.
    pub boost: bool,
    pub shoot: bool,
    /// Hold-fire still allows the mount to rotate and track.
    pub hold: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct LogicOrder {
    turn: crate::network::units::LogicTurn,
    lock: Option<crate::state::weapons::Lock>,
    bullet: Option<i32>,
}

impl Orders {
    pub(crate) fn logic(
        world: &DynamicWorld,
        target: Option<Target>,
        aim: crate::state::game_state::LogicAim,
        boost: bool,
        turn: crate::network::units::LogicTurn,
    ) -> Self {
        use crate::state::weapons::{Lock, ProjectileHit};
        let lock = aim
            .unit
            .map(|id| {
                let hit = if world.players.contains_key(&id) && !world.enemies.contains_key(&id) {
                    ProjectileHit::Player(id)
                } else {
                    ProjectileHit::Unit(id)
                };
                super::targeting::lock_on(world, hit)
            })
            .or_else(|| {
                aim.building.map(|(pos, generation)| Lock {
                    hit: ProjectileHit::Building(pos),
                    generation,
                })
            });
        Self {
            target,
            logic: Some(LogicOrder {
                turn,
                lock,
                bullet: aim.bullet,
            }),
            boost,
            shoot: aim.shoot,
            hold: false,
        }
    }

    pub fn attack(target: Target) -> Self {
        Self {
            target: Some(target),
            shoot: true,
            ..Self::default()
        }
    }

    fn command(
        self,
        world: &DynamicWorld,
        unit: &EnemyUnit,
        w: &MountStats,
        step: (Point, f32),
    ) -> Option<Command> {
        let target = self.target?;
        let stats = unit_stats(unit.unit_type)?;
        if !w.ai_controllable || w.no_attack {
            return None;
        }
        let collision = bullet_collision(w.bullet);
        if self.logic.is_none()
            && !stats.single_target
            && !target.matches(collision.air, collision.ground)
        {
            return None;
        }
        let at = mounts::axis(unit, w);
        let in_range = target.within(at, w.range);
        let rotate = self.shoot && !(self.boost && stats.can_boost) && in_range;
        Some(Command {
            aim: predict_step(
                world.game_state.simulation_version,
                unit,
                target,
                w.bullet,
                step,
            ),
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
    use crate::network::units::StatusContainer;
    let Some(stats) = unit_stats(unit.unit_type) else {
        return Result::default();
    };
    let weapons = weapon_mounts(unit.unit_type);
    let Some(first) = weapons.first() else {
        return Result::default();
    };
    if order.target.is_none()
        && order.logic.is_none()
        && !world.game_state.extras.weapons.contains_key(&unit.id)
    {
        return Result::default();
    }
    let mut shooter = unit.clone();
    // A push can move the muzzle in a different direction from the
    // velocity inherited by a launched bullet. Keep the latter untouched.
    let step = if order.logic.is_some() && delta > 0. {
        (
            crate::network::units::collision::last_step(world, unit.id)
                .unwrap_or((unit.velocity_x, unit.velocity_y)),
            delta,
        )
    } else {
        ((unit.velocity_x, unit.velocity_y), 1.)
    };
    let request = order.command(world, unit, first, step).map(|c| c.aim);
    let look = if order
        .logic
        .is_some_and(|c| c.turn == crate::network::units::LogicTurn::LastAim)
    {
        // The mount has a final aim, but LogicAI returned before looking
        // toward that point in updateMovement.
        None
    } else if order.logic.is_some() {
        // targetp may clear the target while still asking the chassis to
        // turn toward the first mount. Its aim survives the target change.
        (order.shoot && stats.omni_movement && !first.ignore_rotation).then(|| {
            request.unwrap_or_else(|| {
                world
                    .game_state
                    .extras
                    .weapons
                    .get(&unit.id)
                    .and_then(|a| a.mounts.first().map(|m| m.command.aim))
                    .unwrap_or_default()
            })
        })
    } else {
        request.filter(|_| {
            (stats.omni_movement || stats.mech)
                && !stats.circle_target
                && stats.face_target
                && order
                    .target
                    .is_some_and(|t| t.within((unit.x, unit.y), stats.max_range))
        })
    };
    if let Some((x, y)) = look {
        let angle = arc_angle(x - unit.x, y - unit.y);
        let amount = stats.rotate_speed * delta * unit.status_aggregate().speed;
        shooter.rotation = mounts::turn(unit.rotation, angle, amount);
        if let Some(mut current) = world.enemies.get_mut(&unit.id) {
            current.rotation = shooter.rotation;
        }
    }
    let mut shooting = false;
    let mut aim = None;
    let states = &world.game_state.extras.weapons;
    let mut bomber = if stats.auto_drop_bombs {
        states
            .get(&unit.id)
            .filter(|a| a.kind == unit.unit_type)
            .and_then(|a| a.tracking.bomber)
    } else {
        None
    };
    let changed = mounts::update_with(
        world,
        out,
        &shooter,
        delta,
        mounts::Shooter::Local,
        |w, m| {
            if w.ai_controllable && !w.no_attack {
                let independent = order.logic.filter(|_| !stats.single_target);
                m.lock = independent.and_then(|c| c.lock);
                m.logic_bullet = independent.and_then(|c| c.bullet);
                m.logic_point = order
                    .target
                    .filter(|t| {
                        independent.is_some()
                            && m.lock.is_none()
                            && m.logic_bullet.is_none()
                            && t.radius == 0.
                    })
                    .map(|t| t.point);
            }
            if let Some(mut cmd) = order.command(world, unit, w, step) {
                if stats.auto_drop_bombs
                    && !cmd.rotate
                    && super::targeting::bomber_target(world, unit, &mut bomber)
                {
                    cmd.rotate = true;
                    cmd.shoot = !order.hold;
                }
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
    if stats.auto_drop_bombs {
        if let Some(mut arm) = states.get_mut(&unit.id) {
            arm.tracking.bomber = bomber;
        }
    }
    // The controller points each mount toward the predicted target. The
    // unit-level aim stays at the last in-range request while fire is off.
    if let Some(aim) = aim {
        world.weapon_aims.insert((false, unit.id), aim);
    }
    Result { changed, shooting }
}

pub(crate) fn pointer(unit: &EnemyUnit, point: Point) -> Point {
    player_pointer(unit.unit_type, unit.x, unit.y, point)
}

pub(crate) fn player_pointer(kind: i16, x0: f32, y0: f32, point: Point) -> Point {
    let (dx, dy) = (point.0 - x0, point.1 - y0);
    let distance = (dx * dx + dy * dy).sqrt();
    let min = unit_stats(kind).map_or(0.0, |s| s.aim_dst);
    let (x, y) = if distance < min {
        crate::network::units::steering::scale((dx, dy), min)
    } else {
        (dx, dy)
    };
    (x0 + x, y0 + y)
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
    let hit = super::targeting::closest_unit(world, team, at, range, air, ground)?;
    use crate::network::world::ProjectileHit;
    let (ProjectileHit::Unit(id) | ProjectileHit::Player(id)) = hit else {
        return None;
    };
    super::targeting::locked(world, team, hit).map(|target| (id, target))
}
