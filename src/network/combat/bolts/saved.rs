//! A JSON checkpoint owns the cargo once, on the live round. Native saves
//! omit transient bullets. Legacy receiver timers continue to land in driver.rs.
use super::{shot, Load, ID};
use crate::game::{building::driver, bullet_catalog::bullet_stats};
use crate::network::world::{BulletData, BulletMotion, DynamicWorld, Projectile};
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Saved {
    from: i32,
    team: u8,
    cargo: Load,
    at: (f32, f32),
    velocity: (f32, f32),
    age: f32,
    lifetime: f32,
    damage: f32,
    fresh: bool,
}

impl Saved {
    pub(crate) fn valid(&self, width: i32, height: i32) -> bool {
        let inside =
            |p: i32| (0..width).contains(&(p >> 16)) && (0..height).contains(&i32::from(p as i16));
        let spec = driver(271).unwrap();
        let distance = spec.bullet_speed * spec.bullet_lifetime;
        let (vx, vy) = self.velocity;
        let (x, y) = super::center(self.from);
        inside(self.from)
            && inside(self.cargo.target)
            && self.from != self.cargo.target
            && super::distance(self.from, self.cargo.target) <= spec.range
            && (1..=spec.capacity).contains(&self.cargo.total())
            && self.lifetime.is_finite()
            && (0.0..self.lifetime).contains(&self.age)
            && self.damage.is_finite()
            && self.damage >= 0.
            && (vx.hypot(vy) * self.lifetime - distance).abs() < 1.
            && (self.at.0 - x).hypot(self.at.1 - y) <= distance + spec.translation + 1.
    }
}

pub(crate) fn capture(w: &DynamicWorld) -> Vec<Saved> {
    let order = w.game_state.extras.projectile_order.lock().clone();
    super::super::flight_order::Group::ordered(w, order)
        .into_iter()
        .filter_map(|id| {
            let shot = w.projectiles.get(&id)?.value().clone();
            Saved::from_cargo_bolt(&shot)
        })
        .collect()
}

impl Saved {
    pub(crate) fn from_cargo_bolt(p: &Projectile) -> Option<Self> {
        let m = p.motion?;
        let BulletData::Driver(cargo) = m.data else {
            return None;
        };
        Some(Self {
            from: p.source_position?,
            team: p.team,
            cargo,
            at: (m.x, m.y),
            velocity: (m.vx, m.vy),
            age: m.age,
            lifetime: p.total_ticks,
            damage: p.damage,
            fresh: m.just_spawned,
        })
    }
    pub(crate) fn resume(self) -> Projectile {
        let s = self;
        // Do not move a second time, apply the damage rules again or draw
        // from the shared random generator while restoring a live bolt.
        let mut shot = shot(s.from, s.team, 1., s.cargo);
        shot.life = s.lifetime;
        shot.damage = Some(s.damage);
        let mut p = shot.projectile(bullet_stats(ID).unwrap(), 1., (-1., -1.));
        let (vx, vy) = s.velocity;
        p.target_x = p.source_x + vx * s.lifetime;
        p.target_y = p.source_y + vy * s.lifetime;
        p.remaining_ticks = s.lifetime - s.age;
        p.motion = Some(BulletMotion {
            data: BulletData::Driver(s.cargo),
            x: s.at.0,
            y: s.at.1,
            vx,
            vy,
            age: s.age,
            just_spawned: s.fresh,
            initial_angle: shot.angle,
            delta: (0., 0.),
            timers: [0.; 3],
            building_multiplier: None,
            weave: 0.,
            beam_length: 0.,
            detonate: None,
            keep_alive: false,
            helix: None,
        });
        p
    }
}

pub(crate) fn restore_driver_bolts(w: &DynamicWorld, saved: Vec<Saved>) {
    for s in saved {
        let p = s.resume();
        let id = w.next_projectile_id.fetch_add(1, Ordering::Relaxed);
        w.projectiles.insert(id, p);
    }
}
