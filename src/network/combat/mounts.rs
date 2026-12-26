//! Unit weapon origins, aim and per-round launch parameters.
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

type Point = (f32, f32);

fn translate(origin: Point, degrees: f32, x: f32, y: f32) -> Point {
    let a = degrees.to_radians();
    let (sin, cos) = (arc_sin(a), arc_cos(a));
    (
        origin.0 + (x * cos - y * sin),
        origin.1 + (x * sin + y * cos),
    )
}

fn axis(unit: &EnemyUnit, weapon: &MountStats) -> Point {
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
        let id = shot.create_from_unit(world, out, unit);
        // Projectile creation precedes the pitch sample, even on a headless server.
        world.game_state.extras.destruction.lock().rand.next_float();
        if let Some(id) = id {
            if let Some(mut p) = world.projectiles.get_mut(&id) {
                (p.aim_x, p.aim_y) = self.aim;
            }
        }
        id
    }
}

pub(super) fn on_death(world: &DynamicWorld, out: &dyn FrameEmit, unit: &EnemyUnit) {
    if !super::unit_can_shoot(unit) {
        return;
    }
    for weapon in weapon_mounts(unit.unit_type) {
        // The first half of an alternating pair starts loaded.
        if weapon.shoot_on_death && (!weapon.alternate || !weapon.flip_sprite) {
            Round {
                rotation: weapon.base_rotation,
                ..Round::default()
            }
            .launch(world, out, unit, weapon);
        }
    }
}
