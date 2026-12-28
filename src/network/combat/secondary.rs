//! Creation of fragments, interval bullets and the short-lived bullets in a lightning chain.
//! Each child belongs to the original shooter and has its own lifetime and collision history.
use super::projectiles::{
    encode_create_bullet_payload, fire_damage_rule, projectile_armor_multiplier,
    spawn_launcher_unit,
};
use super::{frame_generated_packet, CREATE_BULLET_PACKET_ID};
use crate::game::bullet_catalog::{bullet_collision, bullet_stats, BulletStats};
use crate::game::{arc_angle, offset_degrees};
use crate::network::outbound::FrameEmit;
use crate::network::world::{BulletData, DynamicWorld, MissileOwner, Projectile};
use std::sync::atomic::Ordering;

type Point = (f32, f32);

#[derive(Clone, Copy)]
pub(crate) struct Owner {
    pub team: u8,
    pub unit: i32,
    pub building: Option<i32>,
    pub missile: Option<MissileOwner>,
}

impl Owner {
    pub fn team(team: u8) -> Self {
        Self {
            team,
            unit: -1,
            building: None,
            missile: None,
        }
    }
    pub fn of(shot: &Projectile) -> Self {
        Self {
            team: shot.team,
            unit: shot.shooter_id,
            building: shot.source_position,
            missile: shot.motion.and_then(|m| match m.data {
                BulletData::Missile(owner) => Some(owner),
                _ => None,
            }),
        }
    }
    pub(super) fn multiplier(self, world: &DynamicWorld) -> f32 {
        if let Some(m) = self.missile {
            m.multiplier * fire_damage_rule(world, self.team, false)
        } else if self.building.is_some() {
            fire_damage_rule(world, self.team, true)
        } else if self.unit >= 0 {
            let scale = world
                .enemies
                .get(&self.unit)
                .map_or(1.0, |u| super::effective_unit_damage_multiplier(&u));
            scale * fire_damage_rule(world, self.team, false)
        } else {
            1.0
        }
    }
    fn velocity(self, world: &DynamicWorld) -> Point {
        if let Some(m) = self.missile {
            return m.velocity;
        }
        if self.unit < 0 {
            return (0.0, 0.0);
        }
        world
            .enemies
            .get(&self.unit)
            .map(|u| (u.velocity_x, u.velocity_y))
            .unwrap_or_default()
    }
}

pub(super) fn heading(p: &Projectile) -> f32 {
    p.motion.map_or_else(
        || arc_angle(p.target_x - p.source_x, p.target_y - p.source_y),
        |m| m.heading().0,
    )
}

fn cap(pierce: bool, stats: &BulletStats) -> u8 {
    if !pierce {
        0
    } else if stats.pierce_cap <= 0 {
        u8::MAX
    } else {
        stats.pierce_cap.min(i16::from(u8::MAX)) as u8
    }
}

#[derive(Clone, Copy)]
enum Creation {
    Replicated,
    Driver(crate::network::buildings::driver::Load),
    Processor { parent_velocity: Option<Point> },
}

pub(crate) struct Shot {
    pub owner: Owner,
    pub kind: i16,
    pub at: Point,
    pub angle: f32,
    pub speed: f32,
    pub life: f32,
    pub damage: Option<f32>,
}

impl Shot {
    pub(super) fn fire_driver(
        self,
        world: &DynamicWorld,
        load: crate::network::buildings::driver::Load,
    ) {
        // Clients predict this from the drivers' paired update. The
        // createBullet RPC has no driver data and cannot represent a bolt.
        self.launch_as(
            world,
            &crate::network::outbound::NOOP,
            None,
            (-1., -1.),
            Creation::Driver(load),
        );
    }

    pub(super) fn projectile(&self, b: &BulletStats, scale: f32, aim: Point) -> Projectile {
        let Self {
            owner,
            kind,
            at,
            life,
            damage,
            ..
        } = *self;
        let collision = bullet_collision(kind);
        Projectile {
            target_id: -1,
            shooter_id: owner.unit,
            team: owner.team,
            bullet_id: kind,
            damage: damage.unwrap_or(b.damage) * scale,
            splash_damage: b.splash_damage * scale,
            splash_radius: b.splash_damage_radius,
            status_effect: if b.status > 0 { b.status } else { -1 },
            status_duration: b.status_duration,
            pierce_units: cap(b.pierce, b),
            pierce_buildings: cap(b.pierce_building, b),
            homing_range: b.homing_range,
            homing_power: b.homing_power,
            homing_delay: b.homing_delay,
            collides_air: collision.air,
            collides_ground: collision.ground,
            heals: b.heal_amount > 0.0 || b.heal_percent > 0.0,
            enemy_target_position: None,
            enemy_target_core: false,
            apply_direct_on_impact: false,
            armor_multiplier: projectile_armor_multiplier(kind),
            remaining_ticks: b.lifetime * life,
            total_ticks: b.lifetime * life,
            source_x: at.0,
            source_y: at.1,
            target_x: at.0,
            target_y: at.1,
            lifetime_scale: life,
            source_position: owner.building,
            damage_interval: None,
            damage_timer: 0.0,
            motion: None,
            collided: Vec::new(),
            aim_x: aim.0,
            aim_y: aim.1,
        }
    }

    pub(super) fn create(self, world: &DynamicWorld, out: &dyn FrameEmit) -> Option<i32> {
        self.launch(world, out, None, (-1.0, -1.0))
    }
    pub(super) fn create_from_unit(
        self,
        world: &DynamicWorld,
        out: &dyn FrameEmit,
        unit: &crate::network::world::EnemyUnit,
        aim: Point,
    ) -> Option<i32> {
        self.launch(world, out, Some(unit), aim)
    }
    pub(super) fn launch(
        self,
        world: &DynamicWorld,
        out: &dyn FrameEmit,
        unit: Option<&crate::network::world::EnemyUnit>,
        aim: Point,
    ) -> Option<i32> {
        self.launch_as(world, out, unit, aim, Creation::Replicated)
    }

    /// A processor executes on both peers. A second createBullet RPC
    /// would duplicate the round and each child on the client.
    pub(crate) fn launch_scripted(
        self,
        world: &DynamicWorld,
        out: &dyn FrameEmit,
        unit: Option<&crate::network::world::EnemyUnit>,
        aim: Point,
        parent_velocity: Option<Point>,
    ) -> Option<i32> {
        self.launch_as(
            world,
            out,
            unit,
            aim,
            Creation::Processor { parent_velocity },
        )
    }

    fn launch_as(
        self,
        world: &DynamicWorld,
        out: &dyn FrameEmit,
        unit: Option<&crate::network::world::EnemyUnit>,
        aim: Point,
        creation: Creation,
    ) -> Option<i32> {
        let Self {
            owner,
            kind,
            at,
            angle,
            speed,
            ..
        } = self;
        let b = bullet_stats(kind)?;
        if b.spawn_unit >= 0 {
            let (shooter, position) = owner
                .missile
                .map(|m| (m.shooter, m.position))
                .unwrap_or(((owner.unit >= 0).then_some(owner.unit), owner.building));
            let id = spawn_launcher_unit(
                world, kind, owner.team, shooter, position, at.0, at.1, angle,
            )?;
            if let Some(m) = owner.missile {
                if let Some(mut split) = world.enemies.get_mut(&id) {
                    split.missile_source_generation = m.generation;
                }
            }
            return Some(id);
        }
        let id = world.next_projectile_id.fetch_add(1, Ordering::Relaxed);
        let scale = unit.map_or_else(
            || owner.multiplier(world),
            |unit| {
                super::effective_unit_damage_multiplier(unit)
                    * fire_damage_rule(world, owner.team, false)
            },
        );
        let velocity = match creation {
            Creation::Processor {
                parent_velocity: Some(v),
            } => v,
            _ => unit.map_or_else(|| owner.velocity(world), |u| (u.velocity_x, u.velocity_y)),
        };
        let mut p = self.projectile(b, scale, aim);
        p.initialize_motion(world, id, angle, speed, velocity, b);
        if let Some(motion) = p.motion.as_mut() {
            motion.data = match creation {
                Creation::Driver(cargo) => BulletData::Driver(cargo),
                _ => owner.missile.map_or(BulletData::Empty, BulletData::Missile),
            };
        }
        // init() runs before inherited velocity is added to the parent's vector.
        let base = p.motion.map_or(angle, |m| m.initial_angle);
        let heading = if b.speed > 0.001 {
            arc_angle(
                crate::game::arc_cos(base.to_radians()) * b.speed,
                crate::game::arc_sin(base.to_radians()) * b.speed,
            )
        } else {
            base
        };
        if b.sap_length > 0.0 {
            let reach = b.sap_length
                + world.game_state.extras.destruction.lock().rand.next_float() * b.sap_random;
            let (x, y) = offset_degrees(heading, reach);
            p.target_x = at.0 + x;
            p.target_y = at.1 + y;
        }
        let (angle, speed) = p.emission().unwrap_or((angle, speed));
        if matches!(creation, Creation::Replicated) {
            if let Ok(payload) = encode_create_bullet_payload(
                kind,
                owner.team,
                at.0,
                at.1,
                angle,
                p.damage,
                speed,
                p.lifetime_scale,
            ) {
                if let Ok(frame) = frame_generated_packet(CREATE_BULLET_PACKET_ID, &payload, false)
                {
                    out.broadcast(frame);
                }
            }
        }
        world.projectiles.insert(id, p);
        for kind in b.spawn_first..b.spawn_first + b.spawn_count {
            let angle = heading
                + world
                    .game_state
                    .extras
                    .destruction
                    .lock()
                    .rand
                    .range(b.spawn_spread);
            Shot {
                owner,
                kind,
                at,
                angle,
                speed: 1.0,
                life: 1.0,
                damage: None,
            }
            .launch_as(world, out, unit, (-1.0, -1.0), creation);
        }
        super::beams::fire(world, out, id, b, heading);
        if b.lightning_bullet {
            super::lightning::strike(world, out, owner, kind, at, angle);
        }
        Some(id)
    }
}

pub(super) fn fragments(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    owner: Owner,
    b: &BulletStats,
    at: Point,
    angle: f32,
) -> bool {
    if b.frag_bullet < 0 {
        return false;
    }
    let mut created = false;
    for i in 0..b.frag_bullets {
        let (len, angle, speed, life) = {
            let mut state = world.game_state.extras.destruction.lock();
            let rand = &mut state.rand;
            let len =
                b.frag_offset_min + rand.next_float() * (b.frag_offset_max - b.frag_offset_min);
            let a = angle
                + rand.range(b.frag_random_spread * 0.5)
                + b.frag_angle
                + b.frag_spread * f32::from(i)
                - f32::from(b.frag_bullets - 1) * b.frag_spread * 0.5;
            let speed = b.frag_velocity_min
                + rand.next_float() * (b.frag_velocity_max - b.frag_velocity_min);
            let life = b.frag_life_min + rand.next_float() * (b.frag_life_max - b.frag_life_min);
            (len, a, speed, life)
        };
        let offset = offset_degrees(angle, len);
        let shot = Shot {
            owner,
            kind: b.frag_bullet,
            at: (at.0 + offset.0, at.1 + offset.1),
            angle,
            speed,
            life,
            damage: None,
        };
        created |= shot.create(world, out).is_some();
    }
    created
}

pub(super) fn interval(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    p: &Projectile,
    at: Point,
) -> bool {
    let Some(b) = bullet_stats(p.bullet_id).filter(|b| b.interval_bullet >= 0) else {
        return false;
    };
    let mut created = false;
    for i in 0..b.interval_bullets {
        let random = world
            .game_state
            .extras
            .destruction
            .lock()
            .rand
            .range(b.interval_random_spread);
        let angle = heading(p)
            + random
            + b.interval_angle
            + (f32::from(i) - f32::from(b.interval_bullets - 1) * 0.5) * b.interval_spread;
        let shot = Shot {
            owner: Owner::of(p),
            kind: b.interval_bullet,
            at,
            angle,
            speed: 1.0,
            life: 1.0,
            damage: None,
        };
        created |= shot.create(world, out).is_some();
    }
    created
}

pub(super) fn on_remove(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    p: &Projectile,
    at: Point,
    absorbed: bool,
) -> bool {
    let Some(b) = bullet_stats(p.bullet_id) else {
        return false;
    };
    if !b.frag_on_despawn
        || (absorbed && !b.frag_on_absorb)
        || (b.frag_on_hit && !p.collided.is_empty())
    {
        return false;
    }
    fragments(world, out, Owner::of(p), b, at, heading(p))
}

pub(super) fn at_endpoint(world: &DynamicWorld, out: &dyn FrameEmit, id: i32, at: Point) -> bool {
    let Some(p) = world.projectiles.get(&id).map(|v| v.clone()) else {
        return false;
    };
    let Some(b) = bullet_stats(p.bullet_id) else {
        return false;
    };
    let owner = Owner::of(&p);
    let angle = heading(&p);
    let mut changed = false;
    if b.frag_on_hit || b.frag_on_despawn {
        changed |= fragments(world, out, owner, b, at, angle);
    }
    if b.lightning_bullet || b.lightning > 0 {
        super::lightning::strike(world, out, owner, p.bullet_id, at, angle);
        changed = true;
    }
    changed
}
