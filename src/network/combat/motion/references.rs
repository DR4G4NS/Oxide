//! Processor handles outlive the individual rounds launched on screen.
//! Release the timer pool lock before looking up a live projectile.
use super::{BulletMotion, DynamicWorld, Projectile};
use crate::state::destruction::BulletSample;

impl Projectile {
    fn observation(&self, m: BulletMotion) -> BulletSample {
        BulletSample {
            kind: Some(self.bullet_id),
            team: self.team,
            x: m.x,
            y: m.y,
            delta: m.delta,
            vx: m.vx,
            vy: m.vy,
            angle: m.initial_angle,
            damage: self.damage,
            aim: (self.aim_x, self.aim_y),
            age: m.age,
            life: self.total_ticks,
        }
    }

    pub(in crate::network::combat) fn retire(&self, world: &DynamicWorld, id: i32) {
        if let Some(m) = self.motion {
            world
                .game_state
                .extras
                .destruction
                .lock()
                .timers
                .retire(id, m.timers, || self.observation(m));
        }
    }
}

impl BulletSample {
    pub(crate) fn read(world: &DynamicWorld, key: i32) -> Option<(Self, bool)> {
        let id = {
            let effects = world.game_state.extras.destruction.lock();
            let refs = &effects.timers.references;
            let Some(id) = refs.flight(key) else {
                return refs.sample(key).map(|s| (s, false));
            };
            id
        };
        let p = world.projectiles.get(&id)?;
        Some((p.observation(p.motion?), true))
    }

    pub(crate) fn edit(world: &DynamicWorld, key: i32, change: impl FnOnce(&mut Self)) {
        let id = {
            let mut effects = world.game_state.extras.destruction.lock();
            let refs = &mut effects.timers.references;
            let Some(id) = refs.flight(key) else {
                if let Some(sample) = refs.sample_mut(key) {
                    change(sample);
                }
                return;
            };
            id
        };
        let Some(mut p) = world.projectiles.get_mut(&id) else {
            return;
        };
        let Some(mut m) = p.motion else { return };
        let mut s = p.observation(m);
        change(&mut s);
        p.team = s.team;
        p.damage = s.damage;
        m.x = s.x;
        m.y = s.y;
        m.vx = s.vx;
        m.vy = s.vy;
        m.initial_angle = s.angle;
        if p.total_ticks != s.life || m.age != s.age {
            p.total_ticks = s.life;
            m.age = s.age;
            p.remaining_ticks = s.life - s.age;
        }
        p.motion = Some(m);
    }
}
