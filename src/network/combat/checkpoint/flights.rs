//! A checkpoint owns one entry per bullet group slot. A null entry is
//! the next cargo in the older driver_bolts array. Keeping that single
//! copy lets older readers recover the delivery and avoids a second hit.
use super::point;
use crate::{
    game::{bullet_catalog::bullet_stats, status::STATUS_DYNAMIC},
    network::{
        combat::{bolts, flight_order::Group, projectiles::volley_shot_delay},
        world::{
            BulletData, BulletMotion, DynamicWorld, PendingProjectile, Projectile, ProjectileHit,
        },
    },
    state::destruction::BulletTimers,
};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, sync::atomic::Ordering};

type Aim = ((bool, i32), (f32, f32));

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Flights {
    next: i32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    slots: Vec<(i32, Option<Projectile>)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pending: Vec<(i32, PendingProjectile)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    aims: Vec<Aim>,
    timers: BulletTimers,
    lightning: i32,
}

fn motion(m: &BulletMotion) -> bool {
    let valid_data = match m.data {
        BulletData::Driver(_) => false,
        BulletData::Missile(owner) => {
            point(owner.velocity)
                && owner.multiplier.is_finite()
                && owner.intent.is_none_or(|i| point(i.aim))
        }
        BulletData::Empty => true,
    };
    valid_data
        && point(m.delta)
        && m.building_multiplier.is_none_or(f32::is_finite)
        && m.age >= 0.
        && m.timers.iter().all(|v| v.is_finite())
        && m.detonate.is_none_or(f32::is_finite)
        && m.helix
            .is_none_or(|(s, a, t)| s != 0. && s.is_finite() && a.is_finite() && t.is_finite())
        && [
            m.x,
            m.y,
            m.vx,
            m.vy,
            m.age,
            m.weave,
            m.initial_angle,
            m.beam_length,
        ]
        .into_iter()
        .all(f32::is_finite)
}

fn projectile(p: &Projectile) -> bool {
    let Some(stats) = bullet_stats(p.bullet_id) else {
        return false;
    };
    let time = |t: f32| t >= 0. && (t.is_finite() || stats.lifetime == f32::INFINITY);
    p.motion.as_ref().is_none_or(motion)
        && time(p.total_ticks)
        && time(p.remaining_ticks)
        && p.damage_interval.is_none_or(|t| t.is_finite() && t > 0.)
        && (-1..=STATUS_DYNAMIC).contains(&p.status_effect)
        && p.collided.len() <= u16::MAX as usize
        && !p
            .collided
            .iter()
            .any(|h| matches!(h, ProjectileHit::Player(_)))
        && [
            p.damage,
            p.splash_damage,
            p.splash_radius,
            p.status_duration,
            p.homing_range,
            p.homing_power,
            p.homing_delay,
            p.armor_multiplier,
            p.source_x,
            p.source_y,
            p.target_x,
            p.target_y,
            p.lifetime_scale,
            p.damage_timer,
            p.aim_x,
            p.aim_y,
        ]
        .into_iter()
        .all(f32::is_finite)
}

impl Flights {
    pub(super) fn capture(w: &DynamicWorld) -> (Self, Vec<bolts::Saved>) {
        let extras = &w.game_state.extras;
        let prior = extras.projectile_order.lock().clone();
        let ids = Group::ordered(w, prior);
        let mut slots = Vec::with_capacity(ids.len());
        let mut deliveries = Vec::new();
        for id in ids {
            let Some(mut shot) = w.projectiles.get(&id).map(|p| p.clone()) else {
                continue;
            };
            let record = if let Some(cargo) = bolts::Saved::from_cargo_bolt(&shot) {
                deliveries.push(cargo);
                None
            } else {
                shot.collided
                    .retain(|hit| !matches!(hit, ProjectileHit::Player(_)));
                Some(shot)
            };
            slots.push((id, record));
        }
        let mut pending: Vec<_> = w
            .pending_projectiles
            .iter()
            .map(|p| (*p.key(), p.value().clone()))
            .collect();
        pending.sort_unstable_by_key(|p| p.0);
        let mut aims: Vec<_> = w
            .weapon_aims
            .iter()
            .map(|a| (*a.key(), *a.value()))
            .collect();
        aims.sort_unstable_by_key(|a| a.0);
        let next = w.next_projectile_id.load(Ordering::Relaxed);
        let effects = extras.destruction.lock();
        let mut timers = effects.timers.clone();
        let lightning = effects.next_lightning;
        drop(effects);
        if !timers.references.is_empty() {
            let live = slots
                .iter()
                .filter_map(|(id, p)| p.as_ref()?.motion.as_ref().map(|_| *id))
                .collect();
            timers.references.retain_flights(&live);
        }
        (
            Self {
                next,
                slots,
                pending,
                aims,
                timers,
                lightning,
            },
            deliveries,
        )
    }

    pub(super) fn sampled_ids(&self) -> impl Iterator<Item = i32> + '_ {
        self.slots
            .iter()
            .filter_map(|(id, p)| p.as_ref()?.motion.as_ref().map(|_| *id))
    }

    pub(super) fn reference_ids(&self) -> impl Iterator<Item = i32> + '_ {
        self.sampled_ids().chain(self.timers.references.keys())
    }

    pub(super) fn live_ids(&self) -> impl Iterator<Item = (i32, i16)> + '_ {
        self.slots
            .iter()
            .filter_map(|(id, p)| p.as_ref().map(|p| (*id, p.bullet_id)))
    }

    pub(super) fn valid(&self, cargo: usize) -> bool {
        let mut keys = HashSet::new();
        let mut ids = HashSet::new();
        let mut unique = |id: i32| id > 0 && id < self.next && ids.insert(id);
        (1..i32::MAX).contains(&self.next)
            && self.timers.valid()
            && (self.timers.references.is_empty()
                || self
                    .timers
                    .valid_references(self.next, &self.sampled_ids().collect(), |kind| {
                        bullet_stats(kind).is_some()
                    }))
            && self.aims.iter().all(|&(k, p)| keys.insert(k) && point(p))
            && self.slots.iter().filter(|(_, s)| s.is_none()).count() == cargo
            && self
                .slots
                .iter()
                .all(|(id, p)| unique(*id) && p.as_ref().is_none_or(projectile))
            && self.pending.iter().all(|(id, r)| {
                unique(*id)
                    && projectile(&r.projectile)
                    && r.projectile.motion.is_none()
                    && r.remaining_ticks > 0.
                    && r.remaining_ticks <= 2. * volley_shot_delay(r.projectile.bullet_id)
                    && r.angle.is_finite()
                    && r.pattern.into_iter().all(f32::is_finite)
            })
    }

    pub(super) fn restore(self, w: &DynamicWorld, cargo: Vec<bolts::Saved>) {
        let mut deliveries = cargo.into_iter();
        let mut order = Vec::with_capacity(self.slots.len());
        for (id, shot) in self.slots {
            let bullet =
                shot.unwrap_or_else(|| deliveries.next().expect("validated cargo count").resume());
            w.projectiles.insert(id, bullet);
            order.push(id);
        }
        for (id, p) in self.pending {
            w.pending_projectiles.insert(id, p);
        }
        for (owner, aim) in self.aims {
            w.weapon_aims.insert(owner, aim);
        }
        w.next_projectile_id.store(self.next, Ordering::Relaxed);
        *w.game_state.extras.projectile_order.lock() = order;
        let mut effects = w.game_state.extras.destruction.lock();
        effects.timers = self.timers;
        effects.next_lightning = self.lightning;
    }
}
