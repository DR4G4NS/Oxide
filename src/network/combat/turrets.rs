//! Active turret updates and scheduled volleys.

use super::*;
use crate::network::world::*;
mod airborne;
pub(crate) use airborne::relocate_turret;
mod defense;
pub(crate) use defense::carried_defense;
mod driver;
pub(crate) use driver::carried_turret;
pub(crate) fn projectile_direct_heal_percent(bullet_id: i16) -> Option<f32> {
    let b = crate::game::bullet_catalog::bullet_stats(bullet_id)?;
    (b.heal_percent > 0.0 && crate::game::bullet_catalog::bullet_collision(bullet_id).team)
        .then_some(b.heal_percent)
}

pub(crate) fn projectile_splash_heal_percent(bullet_id: i16) -> Option<f32> {
    let b = crate::game::bullet_catalog::bullet_stats(bullet_id)?;
    (b.heal_percent > 0.0 && b.splash_damage_radius > 0.0).then_some(b.heal_percent)
}

/// A queued round uses the live team and aim of the same building instance.
/// Demolition or replacement invalidates the original emitter.
pub(super) fn fire_scheduled(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta: f32,
    r: crate::state::weapons::ScheduledBarrel,
) -> bool {
    if r.position == crate::network::economy::payload::EMPTY_TILE {
        return r.generation != 0 && airborne::fire(world, out, delta, r);
    }
    let Some(tile) = world
        .tiles
        .get(&r.position)
        .filter(|t| {
            t.generation == r.generation
                && t.block == r.ammo.block
                && t.turret.as_ref().is_some_and(|s| s.control.pending > 0)
        })
        .map(|t| t.clone())
    else {
        return false;
    };
    driver::step(world, out, tile, delta, driver::Phase::Delayed(r))
}

/// Single-domain fixtures can drive the projector pass separately.
pub(crate) fn simulate_turrets(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta: f32,
    power: &std::collections::HashMap<i32, f32>,
) -> bool {
    let mut run = defense_driver(world, out, delta);
    let mut thermal = crate::network::economy::heat::Turns::default();
    crate::network::buildings::activity::advance(
        world,
        delta,
        crate::game::turrets::combat_turret,
        |tile| {
            let energy = power.get(&tile.position).copied().unwrap_or(0.);
            run(tile, energy, &mut thermal)
        },
    )
}

/// Projectors and point defense must see one shared physics index even
/// if a transport updates in between their turns.
pub(crate) fn defense_driver<'a>(
    world: &'a DynamicWorld,
    out: &'a dyn crate::network::outbound::FrameEmit,
    delta: f32,
) -> impl FnMut(DynamicTile, f32, &mut crate::network::economy::heat::Turns) -> bool + 'a {
    let mut shots = None;
    move |tile, energy, thermal| {
        if matches!(tile.block, 255 | 256) {
            let contacts = shots.get_or_insert_with(|| super::contacts::order(world));
            super::force::base::step(world, out, &tile, delta, energy, contacts)
        } else if tile.block == crate::game::building::FORCE.block {
            let contacts = shots.get_or_insert_with(|| super::contacts::order(world));
            super::force::step(world, out, tile, delta, energy, contacts)
        } else if let Some(spec) = crate::game::turrets::support(tile.block) {
            defense::step(world, out, tile, spec, delta, energy)
        } else if crate::game::turrets::turret(tile.block).is_some_and(|s| s.heat > 0.)
            && (tile.enabled || !crate::game::content::block_stats(tile.block).no_update_disabled)
        {
            let (heat, changed) = thermal.turret(world, &tile);
            driver::step(
                world,
                out,
                tile,
                delta,
                driver::Phase::Heated {
                    power: energy,
                    heat,
                },
            ) || changed
        } else {
            driver::step(world, out, tile, delta, driver::Phase::Building(energy))
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod support_tests;
