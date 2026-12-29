use super::*;
use crate::game::turrets::BarrelStats;
use crate::state::weapons::{ScheduledBarrel, ScheduledShot};
use store::Beam;

impl Gun<'_> {
    /// Time.run delays count simulation time, independent of overdrive.
    /// A queued round uses the live angle and aim at the moment of launch.
    pub(super) fn delayed(&mut self, r: ScheduledBarrel) {
        self.control.pending -= 1;
        self.emit(r.ammo, r.barrel);
    }

    pub(super) fn volley(&mut self, a: Ammo) {
        let s = self.stats;
        if s.charge > 0.0 {
            self.world
                .game_state
                .extras
                .destruction
                .lock()
                .rand
                .next_float();
        }
        for mut barrel in s.volley(self.control.phase).iter().copied() {
            if s.summon_radius > 0.0 {
                let mut data = self.world.game_state.extras.destruction.lock();
                let rand = &mut data.rand;
                let angle = rand.next_float() * 360.0;
                let reach = rand.next_float() * s.summon_radius;
                (barrel.x, barrel.y) = translate((barrel.x, barrel.y), angle, reach, 0.0);
                barrel.angle += rand.range(s.summon_spread);
            }
            if barrel.delay > 0.0 {
                if self.tile.position == crate::network::economy::payload::EMPTY_TILE
                    && self.tile.generation == 0
                {
                    self.tile.generation = crate::network::world::next_building_generation();
                }
                self.control.pending += 1;
                self.world
                    .game_state
                    .extras
                    .rounds
                    .lock()
                    .push(ScheduledShot::Turret(ScheduledBarrel {
                        position: self.tile.position,
                        generation: self.tile.generation,
                        ammo: a,
                        barrel,
                    }));
            } else {
                self.emit(a, barrel);
            }
        }
        self.control.phase = (self.control.phase + 1) % s.phases;
        if s.consume_once {
            self.pay(a);
        }
    }

    fn sample(&self, a: Ammo, r: BarrelStats) -> Option<Shot> {
        let b = bullet_stats(a.bullet)?;
        let s = self.stats;
        let mut data = self.world.game_state.extras.destruction.lock();
        let rand = &mut data.rand;
        let at = translate(
            self.origin,
            self.rotation - 90.0,
            s.shoot_x + r.x + rand.range(s.x_rand),
            s.shoot_y + r.y,
        );
        let angle = self.rotation + r.angle + rand.range(s.inaccuracy + b.inaccuracy);
        let mut life = 1.0 - s.life_rand + rand.next_float() * s.life_rand + s.extra_life;
        if bullet_collision(a.bullet).scale_life && b.range > 0.0 {
            let dx = self.control.aim.0 - at.0;
            let dy = self.control.aim.1 - at.1;
            life = ((life + s.life_offset) * (dx * dx + dy * dy).sqrt() / b.range).clamp(
                (s.min_range + a.min_range_change) / b.range,
                (s.range + a.range_change) / b.range,
            );
        }
        let speed = 1.0 - s.velocity_rand + rand.next_float() * s.velocity_rand + s.extra_velocity;
        let owner = Owner {
            missile: None,
            team: self.tile.team,
            unit: -1,
            building: Some(self.tile.position),
        };
        Some(Shot {
            owner,
            kind: a.bullet,
            at,
            angle,
            speed,
            life,
            damage: None,
        })
    }

    fn emit(&mut self, a: Ammo, r: BarrelStats) {
        let s = self.stats;
        let pay = if s.consume_once {
            None
        } else {
            let Some(loaded) = self.loaded() else { return };
            Some(loaded)
        };
        let Some(shot) = self.sample(a, r) else {
            return;
        };
        let angle = shot.angle - self.rotation;
        let id = shot.launch(self.world, self.out, None, self.control.aim);
        if let Some(id) = id.filter(|_| s.block == 374) {
            // Scathe returns a unit ID. An unrelated projectile in the
            // other registry can have the very same numeric ID.
            guidance::mounted(self.world, &mut self.tile, id, self.control.aim);
        } else if let Some(id) = id {
            if let Some(TurretTarget::Body(
                ProjectileHit::Unit(target) | ProjectileHit::Player(target),
            )) = self.control.target
            {
                if let Some(mut p) = self.world.projectiles.get_mut(&id) {
                    p.target_id = target;
                }
            }
            if r.helix != 0 {
                if let Some(mut p) = self.world.projectiles.get_mut(&id) {
                    if let Some(m) = p.motion.as_mut() {
                        m.helix = Some((
                            s.helix_scale,
                            s.helix_magnitude * f32::from(r.helix),
                            s.helix_offset,
                        ));
                    }
                }
            }
            if s.continuous || s.duration > 0.0 {
                self.control.beam = Some(Beam {
                    id,
                    time: s.duration,
                    offset: (r.x, r.y),
                    angle,
                    ammo: a,
                });
                if s.continuous {
                    if let Some(mut p) = self.world.projectiles.get_mut(&id) {
                        (p.aim_x, p.aim_y) = translate(
                            self.origin,
                            self.rotation,
                            s.shoot_y + self.last_length,
                            0.0,
                        );
                    }
                }
            }
        }
        // Headless sound pitch is sampled after BulletType.create.
        self.world
            .game_state
            .extras
            .destruction
            .lock()
            .rand
            .next_float();
        self.control.shots = self.control.shots.wrapping_add(1);
        if let Some(ammo) = pay {
            self.pay(ammo);
        }
    }

    fn update_beam(&mut self, mut b: Beam, ready: bool) -> Option<Beam> {
        let s = self.stats;
        if s.duration > 0.0 && b.time <= 0.0 {
            return None;
        }
        let mut p = self.world.projectiles.get_mut(&b.id)?;
        if p.source_position != Some(self.tile.position) || p.bullet_id != b.ammo.bullet {
            return None;
        }
        let origin = translate(
            self.origin,
            self.rotation - 90.0,
            s.shoot_x + b.offset.0,
            s.shoot_y + b.offset.1,
        );
        (p.source_x, p.source_y) = origin;
        let angle = self.rotation + b.angle;
        let mut age = None;
        if s.duration > 0.0 {
            b.time -= self.scaled / self.efficiency.max(0.00001);
            age = Some(p.total_ticks * b.ammo.optimal_life);
        } else {
            let length = |(x, y): Point| {
                let (dx, dy) = (x - self.origin.0, y - self.origin.1);
                (dx * dx + dy * dy).sqrt()
            };
            let current = length((p.aim_x, p.aim_y));
            let desired = length(self.control.aim).min(s.range);
            let step = s.aim_speed * self.delta;
            self.last_length = if step < 0.0 {
                desired
            } else {
                current + (desired - current).clamp(-step, step)
            };
            (p.aim_x, p.aim_y) = translate(self.origin, self.rotation, self.last_length, 0.0);
            if s.scale_damage {
                let owner = Owner::of(&p);
                p.damage = bullet_stats(p.bullet_id)?.damage
                    * self.efficiency.min(1.0)
                    * (self.scaled / self.delta)
                    * owner.multiplier(self.world);
            }
            if self.control.shooting && ready {
                age = Some(
                    p.total_ticks * b.ammo.optimal_life * self.control.warmup.min(self.efficiency),
                );
            }
        }
        if let Some(m) = p.motion.as_mut() {
            (m.x, m.y) = origin;
            m.initial_angle = angle;
            if let Some(time) = age {
                m.age = time;
                m.keep_alive = true;
                p.remaining_ticks = p.total_ticks - time;
            }
        }
        self.control.fired = true;
        Some(b)
    }

    pub(super) fn follow(&mut self, ready: bool) {
        self.control.beam = self.control.beam.and_then(|b| self.update_beam(b, ready));
        if self.stats.duration > 0.0 && self.control.beam.is_none() {
            self.cool_laser();
        }
    }
}
