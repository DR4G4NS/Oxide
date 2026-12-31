//! World processors instantiate registered ammunition directly. The weapon
//! index is numeric for a unit and typed for an item or liquid turret.
use super::{
    executor::lvar_team, Expr, LAccess, LObject, LVar, SensorValue, SetPropKey, WorldView,
};
use crate::game::{
    bullet_catalog::{bullet_collision, bullet_stats},
    mounts::weapon_mounts,
    turrets::ammunition,
};
use crate::network::combat::{
    avatar,
    secondary::{Owner, Shot},
};
use crate::state::destruction::BulletSample;

#[derive(Clone, Debug)]
pub struct Spec {
    pub result: usize,
    pub operands: [Expr; 12],
}

fn ammo(from: &LObject, weapon: &LVar) -> Option<(i16, bool)> {
    match from {
        LObject::UnitType(kind) => weapon_mounts(*kind)
            .get(weapon.num() as i32 as usize)
            .map(|mount| (mount.bullet, mount.kills_owner)),
        LObject::Block(block) => ammunition(*block)
            .iter()
            .find(|a| {
                if a.item >= 0 {
                    weapon.objval == LObject::Item(a.item)
                } else if a.liquid >= 0 {
                    weapon.objval == LObject::Liquid(a.liquid)
                } else {
                    true
                }
            })
            .map(|a| (a.bullet, false)),
        _ => None,
    }
}

impl WorldView<'_> {
    pub(super) fn spawn_bullet(&self, args: &[LVar; 12]) -> Option<LObject> {
        let [from, index, x, y, rotation, team, source, damage, velocity, life, aim_x, aim_y] =
            args;
        let (kind, kills) = ammo(&from.objval, index)?;
        let stats = bullet_stats(kind)?;
        let body = if let LObject::Unit(id) = source.objval {
            self.world
                .enemies
                .get(&id)
                .map(|unit| unit.clone())
                .or_else(|| avatar::body(self.world, id))
        } else {
            None
        };
        let building = if let LObject::Building(pos) = source.objval {
            self.sensed_building(pos)
        } else {
            None
        };
        let parent = if let LObject::Bullet(id) = source.objval {
            BulletSample::read(self.world, id).map(|(p, _)| (p.team, Some((p.vx, p.vy))))
        } else {
            None
        };
        let team = lvar_team(team)
            .or_else(|| body.as_ref().map(|u| u.team))
            .or_else(|| building.as_ref().map(|b| b.team))
            .or_else(|| parent.map(|p| p.0))
            .unwrap_or(0);
        let mut owner = Owner::team(team);
        owner.unit = body.as_ref().map_or(-1, |u| u.id);
        owner.building = building.as_ref().map(|b| b.position);
        let shot = Shot {
            owner,
            kind,
            at: (x.num() as f32 * 8., y.num() as f32 * 8.),
            angle: rotation.num() as f32,
            speed: velocity.num() as f32,
            life: life.num() as f32,
            damage: (damage.num() >= 0.).then_some(damage.num() as f32),
        };
        let aim = (aim_x.num() as f32 * 8., aim_y.num() as f32 * 8.);
        let created = shot.launch_scripted(
            self.world,
            self.out,
            body.as_ref(),
            aim,
            parent.and_then(|p| p.1),
        );
        if kills && created.is_some() {
            self.set_prop(
                &SetPropKey::Access(LAccess::Health),
                source,
                &LVar::new_num("health", 0.),
            );
        }
        // A missile launcher adds a unit but has no pooled Bullet result.
        Some(
            created
                .filter(|_| stats.spawn_unit < 0)
                .map_or(LObject::Null, |id| {
                    let handle = self
                        .world
                        .game_state
                        .extras
                        .destruction
                        .lock()
                        .timers
                        .references
                        .expose(id);
                    LObject::Bullet(handle)
                }),
        )
    }

    pub(super) fn bullet_sensor(&self, id: i32, access: LAccess) -> SensorValue {
        use LAccess::*;
        let unavailable = if access == Dead {
            SensorValue::Num(1.)
        } else {
            SensorValue::Obj(LObject::Null)
        };
        BulletSample::read(self.world, id)
            .and_then(|(sample, live)| sample.sense(access, live))
            .map_or(unavailable, SensorValue::Num)
    }

    pub(super) fn set_bullet_prop(&self, id: i32, key: &SetPropKey, value: &LVar) {
        use LAccess::*;
        let SetPropKey::Access(key) = key else { return };
        BulletSample::edit(self.world, id, |m| {
            let n = value.num();
            match key {
                Health => m.damage = n as f32,
                X => m.x = n as f32 * 8.,
                Y => m.y = n as f32 * 8.,
                VelocityX => m.vx = (n * 8. / 60.) as f32,
                VelocityY => m.vy = (n * 8. / 60.) as f32,
                // BulletComp.setProp writes the stored angle, independently of velocity.
                Rotation => m.angle = n as f32,
                Team => {
                    m.team = if let LObject::Team(t) = value.objval {
                        t
                    } else {
                        n as i32 as u8
                    }
                }
                Speed => {
                    let length2 = m.vx * m.vx + m.vy * m.vy;
                    let speed = n as f32 * 8.;
                    let target = speed * speed;
                    if length2 > 0. && length2 != target {
                        let ratio = (target / length2).sqrt();
                        m.vx *= ratio;
                        m.vy *= ratio;
                    }
                }
                BulletLifetime => m.life = n as f32,
                BulletTime => m.age = n as f32,
                _ => {}
            }
        });
    }
}

impl BulletSample {
    fn sense(self, access: LAccess, live: bool) -> Option<f64> {
        use LAccess::*;
        // A free slot has no bullet type. Keep the measurements which
        // still exist on the object and leave type-dependent ones unset.
        let n = match access {
            Rotation => self.angle,
            Health => self.damage,
            MaxHealth => bullet_stats(self.kind?)?.damage,
            X => self.x / 8.,
            Y => self.y / 8.,
            VelocityX => self.vx * 60. / 8.,
            VelocityY => self.vy * 60. / 8.,
            Dead => f32::from(!live),
            Team => f32::from(self.team),
            Range => bullet_stats(self.kind?)?.range,
            ShootX => self.aim.0 / 8.,
            ShootY => self.aim.1 / 8.,
            Speed => bullet_stats(self.kind?)?.speed * 60. / 8.,
            Size => bullet_collision(self.kind?).hit_size / 8.,
            Color => return Some(super::control::team_color(self.team)),
            BulletLifetime => self.life,
            BulletTime => self.age,
            _ => return None,
        };
        Some(f64::from(n))
    }
}
