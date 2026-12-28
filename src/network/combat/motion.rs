//! Moving rounds integrate velocity in world coordinates. The initial update
//! is at the muzzle, which matters for delayed bursts and close targets.
use crate::engine::arc_rand::ArcRand;
use crate::game::bullet_catalog::{bullet_collision, bullet_stats, BulletStats};
use crate::game::turn;
use crate::game::{arc_angle, arc_cos, arc_sin};
use crate::network::world::{BulletMotion, DynamicWorld, Projectile};

type Point = (f32, f32);

fn polar(angle: f32, speed: f32) -> Point {
    let a = angle.to_radians();
    // Rotate (speed, 0) as a vector. For zero-speed arcs each component
    // can be a signed zero, even when no position changes.
    let (c, s) = (arc_cos(a), arc_sin(a));
    (speed * c - 0. * s, speed * s + 0. * c)
}

fn length(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

fn scaled(rand: &mut ArcRand, low: f32, high: f32) -> f32 {
    if low == 1.0 && high == 1.0 {
        1.0
    } else {
        low + rand.next_float() * (high - low)
    }
}

impl BulletMotion {
    pub(super) fn elapsed(&mut self, slot: usize, now: f32, interval: f32) -> bool {
        let last = &mut self.timers[slot];
        if now >= *last && now - *last < interval {
            return false;
        }
        *last = now;
        true
    }
    pub(super) fn retire(self, world: &DynamicWorld) {
        world
            .game_state
            .extras
            .destruction
            .lock()
            .timers
            .release(self.timers);
    }

    fn next_position(self, delta: f32) -> Point {
        let (mut x, mut y) = (self.x, self.y);
        if !self.just_spawned {
            x += self.vx * delta;
            y += self.vy * delta;
        }
        if let Some((scale, mag, phase)) = self.helix {
            let d = arc_sin((self.age + phase) / scale) * mag * delta;
            let a = self.heading().0.to_radians();
            x -= arc_sin(a) * d;
            y += arc_cos(a) * d;
        }
        (x, y)
    }

    fn steer(&mut self, point: Point, delta: f32) {
        let angle = turn(
            arc_angle(self.vx, self.vy),
            arc_angle(point.0 - self.x, point.1 - self.y),
            delta,
        );
        (self.vx, self.vy) = polar(angle, length(self.vx, self.vy));
    }

    fn update(
        &mut self,
        stats: &BulletStats,
        delta: f32,
        target: Option<Point>,
        aim: Option<Point>,
    ) {
        let next = self.next_position(delta);
        self.delta = (next.0 - self.x, next.1 - self.y);
        (self.x, self.y) = next;
        if !self.just_spawned {
            let drag = (1.0 - stats.drag * delta).max(0.0);
            self.vx *= drag;
            self.vy *= drag;
        }
        self.just_spawned = false;
        if stats.accel != 0.0 {
            let speed = length(self.vx, self.vy);
            if speed > 0.0 {
                let scale = (speed + stats.accel * delta) / speed;
                self.vx *= scale;
                self.vy *= scale;
            }
        }
        if let Some(point) = target {
            self.steer(point, stats.homing_power * delta * 50.0);
        }
        if let Some(point) = aim {
            self.steer(point, stats.follow_aim_speed * delta);
        }
        if self.weave != 0.0 {
            let phase =
                f64::from(self.age) / f64::from(stats.weave_scale) + std::f64::consts::FRAC_PI_2;
            let turn = f64::from((phase.sin() as f32 * self.weave * delta).to_radians());
            let (sin, cos) = (turn.sin() as f32, turn.cos() as f32);
            (self.vx, self.vy) = (self.vx * cos - self.vy * sin, self.vy * cos + self.vx * sin);
        }
        if self.keep_alive {
            self.keep_alive = false;
        } else {
            self.age += delta;
        }
    }

    pub(crate) fn heading(self) -> (f32, f32) {
        let speed = length(self.vx, self.vy);
        (
            if speed < 0.001 {
                self.initial_angle
            } else {
                arc_angle(self.vx, self.vy)
            },
            speed,
        )
    }
}

impl Projectile {
    pub(super) fn block_armor_multiplier(&self) -> f32 {
        self.armor_multiplier
            * bullet_stats(self.bullet_id).map_or(1., |b| b.block_armor_multiplier)
    }

    pub(super) fn building_multiplier(&self) -> f32 {
        self.motion
            .and_then(|m| m.building_multiplier)
            .unwrap_or_else(|| super::projectile_building_damage_multiplier(self.bullet_id))
    }

    /// The client constructs a bullet with no owner. Encode the effective
    /// velocity here so replays and clients also inherit shooter motion.
    pub(super) fn emission(&self) -> Option<Point> {
        let stats = bullet_stats(self.bullet_id)?;
        let (angle, speed) = self.motion?.heading();
        Some((
            angle,
            if stats.speed > 0.0 {
                speed / stats.speed
            } else {
                1.0
            },
        ))
    }

    pub(crate) fn segment(&self, delta: f32) -> (Point, Point) {
        if let Some(motion) = self.motion {
            return ((motion.x, motion.y), motion.next_position(delta.max(0.0)));
        }
        let position = |remaining: f32| {
            let t = if self.total_ticks <= 0.00001 {
                1.0
            } else {
                (1.0 - remaining / self.total_ticks).clamp(0.0, 1.0)
            };
            (
                self.source_x + (self.target_x - self.source_x) * t,
                self.source_y + (self.target_y - self.source_y) * t,
            )
        };
        (
            position(self.remaining_ticks),
            position(self.remaining_ticks - delta.max(0.0)),
        )
    }

    /// Snapshot velocity only once the shot has actually left the mount.
    pub(super) fn launch_motion(
        &mut self,
        world: &DynamicWorld,
        id: i32,
        angle: f32,
        velocity_scale: f32,
        owner: Point,
    ) {
        let Some(stats) = bullet_stats(self.bullet_id) else {
            return;
        };
        if self.damage_interval.is_some()
            || !bullet_collision(self.bullet_id).collides
            || stats.speed <= 0.0
            || stats.instant_disappear
        {
            return;
        }
        self.initialize_motion(world, id, angle, velocity_scale, owner, stats);
    }

    pub(super) fn initialize_motion(
        &mut self,
        world: &DynamicWorld,
        id: i32,
        angle: f32,
        velocity_scale: f32,
        owner: Point,
        stats: &BulletStats,
    ) {
        let (angle, speed, mut lifetime, timers) = {
            let mut effects = world.game_state.extras.destruction.lock();
            let rand = &mut effects.rand;
            let angle = angle + (stats.angle_offset + rand.range(stats.random_angle_offset));
            let speed = stats.speed
                * velocity_scale
                * scaled(
                    rand,
                    stats.velocity_scale_rand_min,
                    stats.velocity_scale_rand_max,
                );
            let lifetime = stats.lifetime
                * self.lifetime_scale
                * scaled(rand, stats.life_scale_rand_min, stats.life_scale_rand_max);
            (angle, speed, lifetime, effects.timers.take())
        };
        let (mut vx, mut vy) = polar(angle, speed);
        if self.bullet_id == crate::network::buildings::puddles::FIRE_BALL_BULLET_ID {
            // FireBulletType.init replaces the initial speed via Vec2.setLength.
            let chosen =
                0.6 + world.game_state.extras.destruction.lock().rand.next_float() * (2.6 - 0.6);
            let squared = vx * vx + vy * vy;
            if squared != 0.0 {
                let scale = (chosen * chosen / squared).sqrt();
                vx *= scale;
                vy *= scale;
            }
        }
        if stats.keep_velocity {
            let old = length(vx, vy);
            vx += owner.0;
            vy += owner.1;
            let new = length(vx, vy);
            if stats.scale_keep_velocity && new > old {
                lifetime *= old / new;
            }
        }
        let mut weave = stats.weave_mag;
        if weave != 0.0 && stats.weave_random {
            // Arc randomSeed(id, 0, 1) discards one draw for a power-of-two upper endpoint.
            let mut local = ArcRand::new(i64::from(id));
            local.next_long();
            if local.below(2) == 1 {
                weave = -weave;
            }
        }
        self.motion = Some(BulletMotion {
            data: Default::default(),
            delta: (0., 0.),
            building_multiplier: None,
            x: self.source_x,
            y: self.source_y,
            vx,
            vy,
            age: if stats.instant_disappear {
                // BulletType.init uses the type's lifetime, even when the
                // caller supplied a separate scale to the new instance.
                stats.lifetime + 1.0
            } else {
                0.0
            },
            weave,
            initial_angle: angle,
            timers,
            beam_length: 0.0,
            detonate: None,
            just_spawned: true,
            keep_alive: false,
            helix: None,
        });
        self.total_ticks = lifetime;
        self.remaining_ticks = lifetime;
        self.lifetime_scale = lifetime / stats.lifetime.max(0.00001);
        if self.target_x == self.source_x && self.target_y == self.source_y
            || stats.keep_velocity && owner != (0.0, 0.0)
        {
            self.target_x = self.source_x + vx * lifetime;
            self.target_y = self.source_y + vy * lifetime;
        }
    }

    pub(super) fn advance_motion(
        &mut self,
        world: &DynamicWorld,
        delta: f32,
        target: Option<Point>,
    ) -> bool {
        let Some(motion) = &mut self.motion else {
            return false;
        };
        let Some(stats) = bullet_stats(self.bullet_id) else {
            return false;
        };
        let aim = if stats.follow_aim_speed > 0.0 {
            world
                .weapon_aims
                .get(&(false, self.shooter_id))
                .map(|entry| *entry)
        } else {
            None
        };
        // Time.run starts counting down on the following frame. Its first
        // delta need not match the one that primed this shell.
        if let Some(remaining) = motion.detonate.as_mut() {
            *remaining -= delta;
            if *remaining <= 0. {
                motion.age = self.total_ticks;
            }
        }
        let age = motion.age;
        motion.update(stats, delta, target, aim);
        // Trail probability consumes the same generator as the next salvo,
        // including on a headless server. No vanilla interval trail has spread.
        let visible = stats.trail_min_velocity <= 0.0
            || motion.vx * motion.vx + motion.vy * motion.vy
                >= stats.trail_min_velocity * stats.trail_min_velocity;
        if stats.trail_chance > 0. && visible {
            let mut state = world.game_state.extras.destruction.lock();
            if f64::from(state.rand.next_float()) < f64::from(stats.trail_chance) * f64::from(delta)
                && stats.trail_spread > 0.0
            {
                state.rand.next_float();
                state.rand.next_float();
            }
        }
        // BulletType checks interval shots and proximity in this order,
        // sharing timer 2. Malign emits lightning instead of priming a blast.
        // Arc Interval samples global Time.time. Bullet age has not yet
        // consumed this frame's delta, which may differ from its first one.
        let now = *world.game_state.simulation_time.read();
        if stats.trail_interval > 0. && visible {
            motion.elapsed(0, now, stats.trail_interval);
        }
        if stats.artillery_trail_multiplier > 0. {
            let slope = 1. - (age / self.total_ticks - 0.5).abs() * 2.;
            motion.elapsed(0, now, (3. + slope * 2.) * stats.artillery_trail_multiplier);
        }
        let emit = stats.interval_bullet >= 0
            && age >= stats.interval_delay
            && motion.elapsed(2, now, stats.bullet_interval);
        if stats.flak_range > 0.0
            && age >= stats.flak_delay
            && motion.detonate.is_none()
            && motion.elapsed(2, now, stats.flak_interval)
            && in_flak_range(
                world,
                self.team,
                self.bullet_id,
                motion.x,
                motion.y,
                stats.flak_range,
            )
        {
            motion.detonate = Some(stats.explode_delay);
        }
        self.remaining_ticks = (self.total_ticks - motion.age).max(0.);
        self.target_x = motion.x + motion.vx * self.remaining_ticks;
        self.target_y = motion.y + motion.vy * self.remaining_ticks;
        emit
    }
}

fn in_flak_range(world: &DynamicWorld, team: u8, id: i16, x: f32, y: f32, range: f32) -> bool {
    let collision = bullet_collision(id);
    let hit = |kind, tx, ty| {
        let size = crate::game::content::unit_movement(kind).hit_size;
        crate::game::within(x, y, tx, ty, range + size * 0.5)
    };
    if world.enemies.iter().any(|unit| {
        unit.team != team
            && unit.health > 0.0
            && crate::network::units::unit_check_target(
                unit.elevation,
                collision.air,
                collision.ground,
            )
            && crate::game::unit_types::unit_stats(unit.unit_type).is_some_and(|s| {
                s.targetable || (s.vulnerable_with_payloads && !unit.payloads.is_empty())
            })
            && hit(unit.unit_type, unit.x, unit.y)
    }) {
        return true;
    }
    collision.air
        && world.players.iter().any(|player| {
            !player.dead
                && player.team != team
                && crate::network::world::possessed_unit_id(world, player.unit_id).is_none()
                && super::avatar::hittable_size(
                    crate::network::combat::avatar::core_ship_type(world, &player),
                    !player.payloads.is_empty(),
                )
                .is_some()
                && hit(
                    crate::network::combat::avatar::core_ship_type(world, &player),
                    player.x,
                    player.y,
                )
        })
}
