//! Liquid projectiles use their own contact response. Unlike an ordinary
//! shell, a miss leaves no puddle. A cold stream can hit a burning tile
//! before the building and unit collision passes.
use super::{navigation_index, world_to_tile};
use crate::engine::arc_rand::ArcRand;
use crate::game::{bullet_catalog::BulletStats, content::liquid_stats};
use crate::network::{buildings::spills, outbound::FrameEmit, world::DynamicWorld};

type Point = (f32, f32);

fn cell(world: &DynamicWorld, (x, y): Point) -> Option<i32> {
    let (x, y) = (world_to_tile(x), world_to_tile(y));
    navigation_index(world, x, y).map(|_| (x << 16) | y)
}

pub(super) fn impact(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    stats: &BulletStats,
    at: Point,
    delta: f32,
) -> bool {
    let Some(fluid) = liquid_stats(stats.liquid) else {
        return false;
    };
    let mut changed = cell(world, at).is_some_and(|pos| {
        spills::deposit(world, out, pos, pos, stats.liquid, stats.liquid_amount)
    });
    if fluid.temperature <= 0.5 && fluid.flammability < 0.3 {
        let strength = 400.0 * (fluid.heat_capacity / 0.4) * (stats.liquid_amount / 6.0);
        for (dx, dy) in [(0., 0.), (8., 0.), (-8., 0.), (0., 8.), (0., -8.)] {
            if let Some(pos) = cell(world, (at.0 + dx, at.1 + dy)) {
                changed |= world.puddles.has_fire(pos);
                world.puddles.extinguish_fire(pos, strength * delta);
            }
        }
    }
    changed
}

pub(super) fn consumed(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    stats: &BulletStats,
    at: Point,
    id: i32,
    age: f32,
    delta: f32,
) -> bool {
    let Some(fluid) = liquid_stats(stats.liquid) else {
        return false;
    };
    if world.wave_rules.read().attribute("heat") >= fluid.boil_point
        && age >= ArcRand::new(i64::from(id) * 99_999).next_float() * stats.boil_time
    {
        world.game_state.extras.destruction.lock().rand.next_float();
        return true;
    }
    if fluid.temperature <= 0.5 && fluid.flammability < 0.1 {
        if let Some(pos) = cell(world, at).filter(|&pos| world.puddles.has_fire(pos)) {
            world.puddles.extinguish_fire(pos, 100.0 * delta);
            // Removal samples the despawn pitch before the splash.
            world.game_state.extras.destruction.lock().rand.next_float();
            impact(world, out, stats, at, delta);
            return true;
        }
    }
    false
}
