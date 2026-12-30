//! Unit weapon origins, aim and per-round launch parameters.
pub(crate) mod defense;
pub(crate) mod plasma;
pub(crate) mod repair;
use super::secondary::{Owner, Shot};
use crate::game::{
    arc_angle, arc_cos, arc_sin,
    bullet_catalog::{bullet_collision, bullet_stats},
    mounts::{weapon_mounts, MountStats},
};
use crate::network::{
    outbound::FrameEmit,
    world::{DynamicWorld, EnemyUnit},
};

use crate::state::weapons::{Armament, Command, Mount, ScheduledRound, ScheduledShot};

type Point = (f32, f32);

/// Control changes are visible between two simulation steps, including
/// during a pause. Do not advance reload, targeting or any shot timers.
pub(crate) fn accept_input(world: &DynamicWorld, id: i32, kind: i16, aim: Point, shooting: bool) {
    let specs = weapon_mounts(kind);
    if !specs.iter().any(|w| w.controllable) {
        return;
    }
    let mut guns = world
        .game_state
        .extras
        .weapons
        .entry(id)
        .or_insert_with(|| Armament::new(kind));
    if guns.kind != kind {
        *guns = Armament::new(kind);
    }
    for (gun, spec) in guns.mounts.iter_mut().zip(specs) {
        if spec.controllable {
            gun.command = Command {
                aim,
                shoot: shooting,
                rotate: shooting,
            };
            gun.target = None;
            gun.lock = None;
        }
    }
}

pub(super) fn translate(origin: Point, degrees: f32, x: f32, y: f32) -> Point {
    let a = degrees.to_radians();
    let (sin, cos) = (arc_sin(a), arc_cos(a));
    (
        origin.0 + (x * cos - y * sin),
        origin.1 + (x * sin + y * cos),
    )
}

pub(super) fn axis(unit: &EnemyUnit, weapon: &MountStats) -> Point {
    translate((unit.x, unit.y), unit.rotation - 90.0, weapon.x, weapon.y)
}

fn direction(
    unit: &EnemyUnit,
    weapon: &MountStats,
    rotation: f32,
    origin: Point,
    aim: Point,
) -> f32 {
    if weapon.rotate {
        unit.rotation + rotation
    } else {
        arc_angle(aim.0 - origin.0, aim.1 - origin.1)
            + (unit.rotation - arc_angle(aim.0 - unit.x, aim.1 - unit.y))
            + weapon.base_rotation
    }
}

#[derive(Clone, Copy, Default)]
struct Round {
    aim: Point,
    rotation: f32,
    offset: Point,
    spread: f32,
}

impl Round {
    fn sample(self, world: &DynamicWorld, unit: &EnemyUnit, w: &MountStats) -> Option<Shot> {
        let b = bullet_stats(w.bullet)?;
        let mut state = world.game_state.extras.destruction.lock();
        let random = &mut state.rand;
        let at = translate(
            axis(unit, w),
            unit.rotation - 90.0 + self.rotation,
            w.shoot_x + self.offset.0 + random.range(w.x_rand),
            w.shoot_y + self.offset.1 + random.range(w.y_rand),
        );
        let mut life = 1.0 - w.life_rnd + random.next_float() * w.life_rnd + w.extra_life;
        if bullet_collision(w.bullet).scale_life {
            let (dx, dy) = (self.aim.0 - at.0, self.aim.1 - at.1);
            life *= ((dx * dx + dy * dy).sqrt() / b.range).clamp(0.0, 1.0);
        }
        let angle = direction(unit, w, self.rotation, at, self.aim)
            + self.spread
            + random.range(w.inaccuracy + b.inaccuracy);
        let speed = 1.0 - w.velocity_rnd + random.next_float() * w.velocity_rnd + w.extra_velocity;
        Some(Shot {
            owner: Owner {
                missile: (unit.entity_class == 39).then(|| crate::network::world::MissileOwner {
                    velocity: (unit.velocity_x, unit.velocity_y),
                    multiplier: super::effective_unit_damage_multiplier(unit),
                    shooter: unit.missile_shooter,
                    intent: unit.missile_intent,
                    position: unit.missile_source_position,
                    generation: unit.missile_source_generation,
                }),
                team: unit.team,
                unit: unit.id,
                building: None,
            },
            kind: w.bullet,
            at,
            angle,
            speed,
            life,
            damage: None,
        })
    }

    fn launch(
        self,
        world: &DynamicWorld,
        out: &dyn FrameEmit,
        unit: &EnemyUnit,
        w: &MountStats,
    ) -> Option<i32> {
        let shot = self.sample(world, unit, w)?;
        let id = shot.create_from_unit(world, out, unit, self.aim);
        // Projectile creation precedes the pitch sample, even on a headless server.
        world.game_state.extras.destruction.lock().rand.next_float();
        id
    }
}

/// A disconnect or a new core spawn can retire the session before
/// its previous aircraft reaches the ground.
pub(crate) fn release_pilot(world: &DynamicWorld, id: i32) {
    let falling = world
        .game_state
        .extras
        .destruction
        .lock()
        .visible_falls()
        .any(|w| w.unit.id == id);
    if !falling {
        remove(world, id);
        world.weapon_aims.remove(&(false, id));
    }
}

/// Removing a unit detaches its own continuous beams. The remaining
/// lifetime is set even if the beam was about to expire.
pub(crate) fn remove(world: &DynamicWorld, id: i32) {
    let Some((_, armament)) = world.game_state.extras.weapons.remove(&id) else {
        return;
    };
    // Delayed rounds are tied to this body, even if an identical unit
    // receives the retired ID before the next scheduler pass.
    if weapon_mounts(armament.kind)
        .iter()
        .any(|w| w.delay > 0. || w.shot_delay > 0.)
    {
        world
            .game_state
            .extras
            .rounds
            .lock()
            .retain(|shot| !matches!(shot, ScheduledShot::Unit(r) if r.unit == id));
    }
    for (m, stats) in armament.mounts.iter().zip(weapon_mounts(armament.kind)) {
        if !stats.continuous {
            continue;
        }
        let Some(key) = m.continuous else { continue };
        if let Some(mut p) = world
            .projectiles
            .get_mut(&key)
            .filter(|p| p.shooter_id == id && p.source_position.is_none())
        {
            p.remaining_ticks = 10.;
        }
    }
}

pub(super) fn on_death(world: &DynamicWorld, out: &dyn FrameEmit, unit: &EnemyUnit) {
    if !super::unit_can_shoot(unit) {
        return;
    }
    for weapon in weapon_mounts(unit.unit_type) {
        // The first half of an alternating pair starts loaded.
        if weapon.shoot_on_death && (!weapon.alternate || !weapon.flip_sprite) {
            // The proximity weapon uses the last AI aim even on a fixed
            // mount. Its muzzle offset changes the fragment cone.
            let aim = unit
                .missile_target
                .and_then(|t| {
                    super::targeting::resolve_lock(world, unit.team, t).map(|aim| aim.point)
                })
                .unwrap_or_default();
            Round {
                aim,
                rotation: weapon.base_rotation,
                ..Round::default()
            }
            .launch(world, out, unit, weapon);
        }
    }
}

pub(super) use crate::game::{angle_distance, turn};

fn align(m: &mut Mount, w: &MountStats, unit: &EnemyUnit, delta: f32, can_fire: bool) {
    let mut origin = (unit.x, unit.y);
    if w.rotate {
        if !can_fire || !(m.command.rotate || m.command.shoot) {
            return;
        }
        origin = axis(unit, w);
    }
    let a = arc_angle(m.command.aim.0 - origin.0, m.command.aim.1 - origin.1);
    if w.rotate {
        m.target_rotation = a - unit.rotation;
        m.rotation = turn(m.rotation, m.target_rotation, w.rotate_speed * delta);
        let excess = angle_distance(m.rotation, w.base_rotation) - w.rotation_limit * 0.5;
        if excess > 0.0 && w.rotation_limit < 360.0 {
            m.rotation = turn(m.rotation, w.base_rotation, excess);
        }
    } else {
        m.rotation = w.base_rotation;
        m.target_rotation = a;
    }
}

fn builder_command(world: &DynamicWorld, unit: &EnemyUnit, w: &MountStats) -> Command {
    let aim =
        crate::network::buildings::plans::active_build_target(world, unit).unwrap_or_else(|| {
            translate(
                axis(unit, w),
                unit.rotation - 90.0 + w.base_rotation,
                w.shoot_x,
                w.shoot_y,
            )
        });
    Command {
        aim,
        shoot: false,
        rotate: true,
    }
}

/// An alternating mount changes both selectors on the downward crossing of
/// half reload. This update still uses the selector from before the crossing.
fn trigger(
    world: &DynamicWorld,
    mounts: &mut [Mount],
    w: &MountStats,
    unit: &EnemyUnit,
    control: Command,
    delta: f32,
    speed: f32,
) -> bool {
    let can_fire = super::unit_can_shoot(unit);
    let i = usize::from(w.index);
    let m = &mut mounts[i];
    let control = if w.no_attack && !w.repair_beam {
        builder_command(world, unit, w)
    } else {
        control
    };
    // Automatic weapons warm using the previous trigger state, before
    // choosing the new target for this frame.
    let warm_trigger = if !w.controllable && w.auto_target {
        m.command.shoot
    } else {
        control.shoot
    };
    m.command = control;
    let before = m.reload;
    m.reload = (m.reload - super::effective_unit_reload_delta(unit, delta)).max(0.0);
    let warming = (can_fire && warm_trigger) || m.charging || m.continuous.is_some();
    let target = if warming { 1.0 } else { 0.0 };
    let change = delta * w.shoot_warmup_speed;
    if w.linear_warmup {
        m.warmup += (target - m.warmup).clamp(-change, change);
    } else {
        m.warmup += (target - m.warmup) * change.clamp(0.0, 1.0);
    }
    // At the start of this update a just-expired beam still contributes
    // to warmup. It no longer holds the reload at its maximum.
    if m.continuous.is_some_and(|id| {
        world
            .projectiles
            .get(&id)
            .is_none_or(|p| p.bullet_id != w.bullet || p.remaining_ticks <= 0.0)
    }) {
        m.continuous = None;
    }
    align(m, w, unit, delta, can_fire);
    m.command.shoot |= w.always_shooting;
    if m.continuous.is_some() {
        m.reload = w.reload;
    }
    let selected = !w.alternate || m.side == w.flip_sprite;
    let flip = w.alternate
        && selected
        && w.other_side >= 0
        && m.reload <= w.reload * 0.5
        && before > w.reload * 0.5;
    let aim = if w.rotate {
        m.rotation
    } else {
        unit.rotation + w.base_rotation
    };
    let ready = m.command.shoot
        && can_fire
        && selected
        && m.warmup >= w.min_warmup
        && speed >= w.min_shoot_velocity
        && (w.max_shoot_velocity < 0.0 || speed <= w.max_shoot_velocity)
        && (m.reload <= 0.0001 || (w.always_continuous && m.continuous.is_none()))
        && (!w.kills_owner || m.shots == 0)
        && (w.always_shooting || angle_distance(aim, m.target_rotation) <= w.shoot_cone);
    if ready {
        m.reload = w.reload;
        m.charging = w.delay > 0.0;
    }
    if flip {
        m.side = !m.side;
        if let Some(other) = mounts.get_mut(w.other_side as usize) {
            other.side = !other.side;
        }
    }
    ready
}

fn rounds(id: i32, m: &mut Mount, w: &MountStats, mut emit: impl FnMut(ScheduledRound)) {
    for i in 0..w.shots {
        let barrels = i32::from(w.barrels.max(1));
        let offset = if barrels > 1 {
            let slot = m
                .barrel
                .wrapping_add(i32::from(w.barrel_offset))
                .rem_euclid(barrels);
            m.barrel = m.barrel.wrapping_add(1);
            (slot as f32 - (barrels - 1) as f32 * 0.5) * w.barrel_spacing
        } else {
            0.0
        };
        let signs: &[i8] = if w.helix_scale != 0.0 { &[-1, 1] } else { &[0] };
        for &helix in signs {
            m.shots = m.shots.wrapping_add(1);
            emit(ScheduledRound {
                unit: id,
                kind: w.unit,
                mount: w.index,
                offset,
                spread: f32::from(i) * w.spread - f32::from(w.shots - 1) * w.spread * 0.5,
                delay: w.delay + f32::from(i) * w.shot_delay,
                helix,
            });
        }
    }
}

/// Only a callback that this weapon can emit may survive a restart.
/// An elapsed delay can be shorter than the original shot delay.
pub(super) fn valid_round(saved: &ScheduledRound) -> bool {
    let Some(w) = weapon_mounts(saved.kind).get(usize::from(saved.mount)) else {
        return false;
    };
    (0..i32::from(w.barrels.max(1))).any(|barrel| {
        let mut m = Mount {
            barrel,
            ..Mount::default()
        };
        let mut found = false;
        rounds(saved.unit, &mut m, w, |r| {
            found |= saved.delay > 0.
                && saved.delay <= r.delay
                && saved.helix == r.helix
                && saved.offset == r.offset
                && saved.spread == r.spread;
        });
        found
    })
}

fn fire(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    unit: &EnemyUnit,
    m: &mut Mount,
    w: &MountStats,
    r: ScheduledRound,
) -> bool {
    m.charging = false;
    let shot = Round {
        aim: m.command.aim,
        rotation: m.rotation,
        offset: (r.offset, 0.0),
        spread: r.spread,
    };
    let Some(id) = shot.launch(world, out, unit, w) else {
        return false;
    };
    if w.continuous {
        m.continuous = Some(id);
        if let Some(mut p) = world.projectiles.get_mut(&id) {
            let at = (p.source_x, p.source_y);
            let angle = direction(unit, w, m.rotation, at, m.command.aim);
            (p.aim_x, p.aim_y) = translate(at, angle, w.shoot_y + m.last_length, 0.0);
        }
    }
    if r.helix != 0 {
        if let Some(mut p) = world.projectiles.get_mut(&id) {
            if let Some(motion) = p.motion.as_mut() {
                motion.helix = Some((
                    w.helix_scale,
                    w.helix_magnitude * f32::from(r.helix),
                    w.helix_offset,
                ));
            }
        }
    }
    true
}

/// Time.run executes in submission order at the start of a later frame.
/// The barrel is fixed at submission. Coordinates, aim and velocity are live.
pub(crate) fn advance_scheduled(world: &DynamicWorld, out: &dyn FrameEmit, delta: f32) -> bool {
    // A callback can queue a laser arc. Time.update visits these new
    // callbacks in the same pass, after all earlier submissions. Each
    // pending delay must advance exactly once and firing must run unlocked.
    let queue = &world.game_state.extras.rounds;
    let mut batch = std::mem::take(&mut *queue.lock());
    if batch.is_empty() {
        return false;
    }
    let mut waiting = Vec::new();
    let mut changed = false;
    loop {
        for mut shot in batch.drain(..) {
            let remaining = match &mut shot {
                ScheduledShot::Unit(r) => &mut r.delay,
                ScheduledShot::Turret(r) => &mut r.barrel.delay,
                ScheduledShot::Arc(r) => &mut r.delay,
            };
            *remaining -= delta.max(0.);
            if *remaining > 0. {
                waiting.push(shot);
                continue;
            }
            let r = match shot {
                ScheduledShot::Unit(r) => r,
                ScheduledShot::Arc(a) => {
                    changed |= super::lightning::fire_scheduled(world, out, a);
                    continue;
                }
                ScheduledShot::Turret(r) => {
                    changed |= super::turrets::fire_scheduled(world, out, delta, r);
                    continue;
                }
            };
            let Some(unit) = world
                .enemies
                .get(&r.unit)
                .map(|u| u.clone())
                .or_else(|| super::avatar::body(world, r.unit))
                .or_else(|| world.observed_fall(r.unit).map(|(body, _)| body))
                .filter(|u| u.unit_type == r.kind)
            else {
                continue;
            };
            let idx = usize::from(r.mount);
            let Some(w) = weapon_mounts(r.kind).get(idx) else {
                continue;
            };
            let states = &world.game_state.extras.weapons;
            let Some(mut m) = states
                .get(&r.unit)
                .filter(|s| s.kind == r.kind)
                .and_then(|s| s.mounts.get(idx).copied())
            else {
                continue;
            };
            changed |= fire(world, out, &unit, &mut m, w, r);
            if let Some(mut s) = states.get_mut(&r.unit).filter(|s| s.kind == r.kind) {
                s.mounts[idx] = m;
            }
        }
        let mut fresh = queue.lock();
        if fresh.is_empty() {
            *fresh = waiting;
            break;
        }
        std::mem::swap(&mut *fresh, &mut batch);
    }
    changed
}

pub(crate) fn controlled(w: &MountStats) -> bool {
    w.controllable && !w.point_defense && !w.repair_beam && !w.shoot_on_death
}

fn follow_muzzle(world: &DynamicWorld, unit: &EnemyUnit, w: &MountStats, m: &mut Mount) {
    let Some(id) = m.continuous else {
        return;
    };
    let Some(mut p) = world.projectiles.get_mut(&id) else {
        return;
    };
    let at = translate(
        axis(unit, w),
        unit.rotation - 90.0 + m.rotation,
        w.shoot_x,
        w.shoot_y,
    );
    let angle = direction(unit, w, m.rotation, at, m.command.aim);
    let (dx, dy) = (m.command.aim.0 - at.0, m.command.aim.1 - at.1);
    let length = (dx * dx + dy * dy).sqrt().min(w.range);
    m.last_length = length;
    let end = translate(at, angle, length, 0.0);
    (p.source_x, p.source_y) = at;
    (p.aim_x, p.aim_y) = end;
    (p.target_x, p.target_y) = translate(at, angle, w.range, 0.0);
    if let Some(motion) = p.motion.as_mut() {
        (motion.x, motion.y) = at;
        motion.initial_angle = unit.rotation + m.rotation;
    }
}

pub(crate) fn update(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    unit: &EnemyUnit,
    command: Command,
    delta: f32,
) -> bool {
    let heal = repair::update(world, unit, Some(command), delta);
    heal | update_with(world, out, unit, delta, Shooter::Player, |_, m| {
        m.idle = 0.0;
        command
    })
}

/// A remote player supplies a velocity. A controller on this server
/// uses the length of its last physics step, including slides and pushes.
#[derive(Clone, Copy)]
pub(super) enum Shooter {
    Player,
    Local,
}

impl Shooter {
    fn speed(self, world: &DynamicWorld, unit: &EnemyUnit, delta: f32) -> f32 {
        let ((x, y), elapsed) = match self {
            Self::Player => ((unit.velocity_x, unit.velocity_y), 1.),
            Self::Local if delta > 0. => (
                crate::network::units::collision::displacement(world, unit.id),
                delta,
            ),
            Self::Local => return 0.,
        };
        (x * x + y * y).sqrt() / elapsed
    }
}

/// A killed aircraft stops steering and acquiring new AI targets. The
/// physical weapons continue to act on their last command until impact.
pub(super) fn descending(world: &DynamicWorld, out: &dyn FrameEmit, unit: &EnemyUnit, delta: f32) {
    if world.game_state.extras.weapons.contains_key(&unit.id)
        || weapon_mounts(unit.unit_type)
            .iter()
            .any(|w| w.point_defense || (w.no_attack && controlled(w)))
    {
        repair::descending(world, unit, delta);
        update_with(world, out, unit, delta, Shooter::Local, |_, m| m.command);
    }
}

pub(super) fn update_with(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    unit: &EnemyUnit,
    delta: f32,
    shooter: Shooter,
    mut command_for: impl FnMut(&MountStats, &mut Mount) -> Command,
) -> bool {
    use crate::network::units::apply_status_in_world;
    super::abilities::before_mounts(world, out, unit, delta);
    let weapons = weapon_mounts(unit.unit_type);
    if weapons.is_empty() {
        return false;
    }
    let states = &world.game_state.extras.weapons;
    let mut state = states
        .get(&unit.id)
        .filter(|s| s.kind == unit.unit_type)
        .map(|s| s.clone())
        .unwrap_or_else(|| Armament::new(unit.unit_type));
    let mut changed = false;
    let mut measured = None;
    for w in weapons {
        if w.point_defense {
            if let Some(frame) = world.game_state.extras.bullet_frame.lock().as_mut() {
                frame.point_defense.insert(unit.id);
            }
            changed |= defense::advance_mount(world, out, unit, &mut state, w, delta.max(0.));
            continue;
        }
        if !controlled(w) {
            continue;
        }
        let i = usize::from(w.index);
        let m = &mut state.mounts[i];
        let command = command_for(w, m);
        let speed = if w.min_shoot_velocity > 0. || w.max_shoot_velocity >= 0. {
            *measured.get_or_insert_with(|| shooter.speed(world, unit, delta))
        } else {
            0.
        };
        let ready = trigger(
            world,
            &mut state.mounts,
            w,
            unit,
            command,
            delta.max(0.0),
            speed,
        );
        if w.continuous {
            follow_muzzle(world, unit, w, &mut state.mounts[i]);
        }
        if !ready {
            continue;
        }
        if w.shoot_status > 0 {
            if let Some(mut firing) = world.enemies.get_mut(&unit.id) {
                apply_status_in_world(&mut *firing, world, w.shoot_status, w.shoot_status_duration);
            }
        }
        if w.delay > 0.0 {
            world.game_state.extras.destruction.lock().rand.next_float();
        }
        let m = &mut state.mounts[i];
        let mut queued = Vec::new();
        rounds(unit.id, m, w, |r| queued.push(r));
        for r in queued {
            if r.delay > 0.0 {
                world
                    .game_state
                    .extras
                    .rounds
                    .lock()
                    .push(ScheduledShot::Unit(r));
                changed = true;
            } else {
                changed |= fire(world, out, unit, m, w, r);
            }
        }
    }
    // A native read can resume an AI on a descending aircraft. It is
    // absent from the normal targeting table but owns its group slot
    // and its mount timers until impact.
    if world.enemies.contains_key(&unit.id)
        || world.players.contains_key(&unit.id)
        || (unit.health <= 0. && world.unit_group_order.lock().contains(&unit.id))
    {
        states.insert(unit.id, state);
    }
    changed
}
