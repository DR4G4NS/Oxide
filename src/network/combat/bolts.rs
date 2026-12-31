//! Mass-driver bolts move and can collide like other rounds, but they
//! deliver to a specific receiver instance during the update pass, before
//! unit collisions. An intercepted load scatters. Only a direct hit makes
//! the cargo itself explode.
use super::secondary::{Owner, Shot};
use crate::game::{
    angle_distance, arc_angle, building::driver, content::item_stats, offset_degrees,
};
use crate::network::buildings::driver::{direction, distance, Load};
use crate::network::world::{BulletData, DynamicWorld, Projectile};
use crate::state::destruction::Explosion;

mod saved;
pub use saved::Saved;
pub(crate) use saved::{capture, restore_driver_bolts};

pub(crate) const ID: i16 = 112;
const HIT_DISTANCE: f32 = 7.;

fn center(p: i32) -> (f32, f32) {
    ((p >> 16) as f32 * 8., f32::from(p as i16) * 8.)
}

fn shot(from: i32, team: u8, scale: f32, load: Load) -> Shot {
    let spec = driver(271).unwrap();
    let angle = direction(from, load.target);
    let (dx, dy) = offset_degrees(angle, spec.translation);
    let (x, y) = center(from);
    Shot {
        owner: Owner {
            building: Some(from),
            ..Owner::team(team)
        },
        kind: ID,
        at: (x + dx, y + dy),
        angle,
        speed: spec.bullet_speed * scale,
        life: spec.bullet_lifetime / scale,
        damage: Some(load.total() as f32 * 0.5),
    }
}

pub(crate) fn launch(w: &DynamicWorld, from: i32, team: u8, scale: f32, load: Load) {
    shot(from, team, scale, load).fire_driver(w, load);
    w.game_state.extras.destruction.lock().rand.next_float(); // firing pitch
}

pub(super) fn receive(w: &DynamicWorld, p: &mut Projectile) -> bool {
    let (Some(from), Some(m)) = (p.source_position, &mut p.motion) else {
        return false;
    };
    let BulletData::Driver(load) = &mut m.data else {
        return false;
    };
    let dst = |(x, y): (f32, f32)| {
        let (dx, dy) = (x - m.x, y - m.y);
        (dx * dx + dy * dy).sqrt()
    };
    let (tx, ty) = center(load.target);
    let path = distance(from, load.target);
    let traveled = dst(center(from));
    let remaining = dst((tx, ty));
    // A long update can jump across the receiving barrel entirely.
    let passed = traveled > path
        && angle_distance(arc_angle(tx - m.x, ty - m.y), direction(load.target, from)) < 2.;
    let aligned = remaining <= HIT_DISTANCE && (traveled + remaining - path).abs() < 4.;
    if !(passed || aligned) || !load.receive(w) {
        return false;
    }
    w.game_state.extras.destruction.lock().rand.next_float(); // receiving pitch
    true
}

pub(super) fn scatter(w: &DynamicWorld, p: &Projectile, hit: bool) {
    let Some(m) = p.motion else { return };
    let BulletData::Driver(load) = m.data else {
        return;
    };
    let damage = hit && w.wave_rules.read().damage_explosions;
    let mut queue = w.game_state.extras.destruction.lock();
    if hit {
        // Collision calls the despawn callback inside the hit callback.
        queue.rand.next_float();
    }
    // Even zero-sized stacks draw an integer. Only the visible drops
    // draw an angle, including overflow at a saturated receiver.
    for n in load.items {
        if queue.rand.below(u32::from(n) + 1) > 0 {
            queue.rand.next_float();
        }
    }
    if !damage {
        return;
    }
    let (mut fuel, mut explosive, mut charge) = (0., 0., 0.);
    for (i, n) in load.items.into_iter().enumerate().filter(|(_, n)| *n > 0) {
        let Some(material) = item_stats(i as i16) else {
            continue;
        };
        explosive += material.explosiveness * f32::from(n);
        fuel += material.flammability * f32::from(n);
        charge += material.charge * (f64::from(n).powf(f64::from(1.1f32)) as f32) * 25.;
    }
    super::destruction::schedule(
        &mut queue,
        m.x,
        m.y,
        Explosion {
            ignore: None,
            radius: 1.,
            explosive: explosive / 10.,
            fuel: fuel / 10.,
            charge,
        },
    );
}

#[cfg(test)]
mod tests;
