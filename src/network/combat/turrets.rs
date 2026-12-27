//! Turret/base combat simulation: ammo, aim, base menders/turrets,
//! simulate_turrets.

use super::*;
use crate::network::buildings::snapshot::dynamic_tile_health;
use crate::network::world::*;
mod defense;
mod driver;
pub(crate) fn projectile_direct_heal_percent(bullet_id: i16) -> Option<f32> {
    let b = crate::game::bullet_catalog::bullet_stats(bullet_id)?;
    (b.heal_percent > 0.0 && crate::game::bullet_catalog::bullet_collision(bullet_id).team)
        .then_some(b.heal_percent)
}

pub(crate) fn projectile_splash_heal_percent(bullet_id: i16) -> Option<f32> {
    let b = crate::game::bullet_catalog::bullet_stats(bullet_id)?;
    (b.heal_percent > 0.0 && b.splash_damage_radius > 0.0).then_some(b.heal_percent)
}

/// First damaged allied building intersected by the authoritative mouse ray.
/// `collidesTeam` bullets use this instead of snapping to the nearest repair
/// target, preserving Java's explicit manual aiming semantics.
pub(crate) fn damaged_allied_building_on_ray(
    world: &DynamicWorld,
    team: u8,
    source_x: f32,
    source_y: f32,
    target_x: f32,
    target_y: f32,
) -> Option<(i32, f32, f32)> {
    let mut seen = HashSet::new();
    let mut candidates = world
        .tiles
        .iter()
        .filter_map(|tile| {
            if tile.block == 0
                || tile.team != team
                || !seen.insert(tile.position)
                || building_heal_suppressed(world, tile.position, tile.block)
            {
                return None;
            }
            let maximum = crate::game::content::block_health(tile.block);
            if dynamic_tile_health(&tile) >= maximum - 0.0001 {
                return None;
            }
            let x = (tile.position >> 16) as i16 as f32 * 8.0;
            let y = tile.position as i16 as f32 * 8.0;
            let radius = f32::from(crate::game::content::block_size(tile.block)) * 4.0 + 2.0;
            point_hits_segment(x, y, source_x, source_y, target_x, target_y, radius)
                .map(|progress| (progress, tile.position, x, y))
        })
        .collect::<Vec<_>>();
    candidates.extend(world.base_buildings.iter().filter_map(|building| {
        if building.team != team
            || !seen.insert(building.position)
            || building_heal_suppressed(world, building.position, building.block)
            || building.health >= crate::game::content::block_health(building.block) - 0.0001
        {
            return None;
        }
        let x = (building.position >> 16) as i16 as f32 * 8.0;
        let y = building.position as i16 as f32 * 8.0;
        let radius = f32::from(crate::game::content::block_size(building.block)) * 4.0 + 2.0;
        point_hits_segment(x, y, source_x, source_y, target_x, target_y, radius)
            .map(|progress| (progress, building.position, x, y))
    }));
    candidates
        .into_iter()
        .min_by(|left, right| left.0.total_cmp(&right.0))
        .map(|(_, position, x, y)| (position, x, y))
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ManualAim {
    pub(crate) target_id: i32,
    pub(crate) distance: f32,
    pub(crate) x: f32,
    pub(crate) y: f32,
}

/// Resolves an authoritative firing ray from the latest client aim. A manual
/// shot is valid even when it points at empty ground; `target_id` is only an
/// optimization for direct unit impacts, while the projectile/building and
/// PvP collision passes still inspect the complete segment.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_manual_aim(
    world: &DynamicWorld,
    team: u8,
    source_x: f32,
    source_y: f32,
    aim_x: f32,
    aim_y: f32,
    range: f32,
    can_target: impl Fn(&EnemyUnit) -> bool,
) -> Option<ManualAim> {
    if !aim_x.is_finite() || !aim_y.is_finite() || !range.is_finite() || range <= 0.0 {
        return None;
    }
    let dx = aim_x - source_x;
    let dy = aim_y - source_y;
    let raw_distance = dx.hypot(dy);
    if raw_distance <= 0.001 {
        return None;
    }
    let distance = raw_distance.min(range);
    let target_x = source_x + dx / raw_distance * distance;
    let target_y = source_y + dy / raw_distance * distance;
    let target_id = world
        .enemies
        .iter()
        .filter(|unit| unit.team != team && can_target(unit))
        .filter_map(|unit| {
            let along =
                point_hits_segment(unit.x, unit.y, source_x, source_y, target_x, target_y, 8.0)?;
            Some((along, unit.id))
        })
        .min_by(|left, right| left.0.total_cmp(&right.0))
        .map_or(-1, |(_, id)| id);
    Some(ManualAim {
        target_id,
        distance,
        x: target_x,
        y: target_y,
    })
}

/// SOL-001: prebuilt map menders repair the owning team's damaged buildings
/// in range (dynamic tiles and base buildings). Same heal rate as dynamic
/// menders (heal_percent of max health per reload); power is approximated
/// as always available.
pub(crate) fn simulate_base_menders(world: &DynamicWorld, delta_ticks: f32) -> bool {
    // A loaded map building is represented in both registries. The dynamic
    // tile is authoritative; only run this compatibility path for base-only
    // entries, otherwise a prebuilt mender would heal twice per cycle.
    let base_candidates: Vec<i32> = world
        .base_buildings
        .iter()
        .filter(|building| crate::network::economy::mender_spec(building.block).is_some())
        .map(|building| *building.key())
        .collect();
    let keys: Vec<i32> = base_candidates
        .into_iter()
        .filter(|key| !world.tiles.contains_key(key))
        .collect();
    let mut changed = false;
    for key in keys {
        let Some(building) = world.base_buildings.get(&key).map(|b| b.clone()) else {
            continue;
        };
        let Some(spec) = crate::network::economy::mender_spec(building.block) else {
            continue;
        };
        let source_x = (building.position >> 16) as i16 as f32 * 8.0;
        let source_y = building.position as i16 as f32 * 8.0;
        let mut progress = *world.base_mender_progress.entry(key).or_insert(0.0).value();
        progress += delta_ticks;
        if progress < spec.reload {
            world.base_mender_progress.insert(key, progress);
            continue;
        }
        world.base_mender_progress.insert(key, 0.0);
        let heal_scale = spec.strength / 100.0;
        let in_range = |x: f32, y: f32| (x - source_x).hypot(y - source_y) <= spec.range;
        // Heal damaged dynamic tiles of the same team in range.
        let dynamic: Vec<i32> = world
            .tiles
            .iter()
            .filter(|tile| {
                tile.team == building.team
                    && tile.health < crate::game::content::block_health(tile.block)
            })
            .map(|tile| (tile.position, tile.team, tile.health))
            .filter(|(pos, _, _)| {
                in_range(
                    (pos >> 16) as i16 as f32 * 8.0,
                    (*pos & 0xFFFF) as i16 as f32 * 8.0,
                )
            })
            .map(|(pos, _, _)| pos)
            .collect();
        for position in dynamic {
            if let Some(mut target) = world.tiles.get_mut(&position) {
                let maximum = crate::game::content::block_health(target.block);
                target.health = (target.health + maximum * heal_scale).min(maximum);
                changed = true;
            }
        }
        // Heal damaged base buildings of the same team in range.
        let base_candidates: Vec<i32> = world
            .base_buildings
            .iter()
            .filter(|b| {
                b.team == building.team
                    && b.health < crate::game::content::block_health(b.block)
                    && in_range(
                        (b.position >> 16) as i16 as f32 * 8.0,
                        b.position as i16 as f32 * 8.0,
                    )
            })
            .map(|b| *b.key())
            .collect();
        // Do not heal the compatibility copy when the authoritative dynamic
        // tile exists at the same position.
        let base: Vec<i32> = base_candidates
            .into_iter()
            .filter(|position| !world.tiles.contains_key(position))
            .collect();
        for position in base {
            if let Some(mut target) = world.base_buildings.get_mut(&position) {
                let maximum = crate::game::content::block_health(target.block);
                if target.health < maximum {
                    target.health = (target.health + maximum * heal_scale).min(maximum);
                    changed = true;
                }
            }
        }
    }
    changed
}

/// Older checkpoints can have only the base map entry. Materialize
/// these once, then share the same firing and persistence path.
fn load_base_turrets(world: &DynamicWorld) {
    use crate::network::buildings::turret::insert;
    let entries: Vec<_> = world
        .base_buildings
        .iter()
        .filter(|b| crate::game::turrets::combat_turret(b.block) && b.health > 0.0)
        .map(|b| b.key().to_owned())
        .collect();
    for key in entries {
        if world.tiles.contains_key(&key) {
            continue;
        }
        let Some(b) = world.base_buildings.get(&key).map(|b| b.clone()) else {
            continue;
        };
        let mut t = DynamicTile {
            block: b.block,
            team: b.team,
            position: key,
            health: b.health,
            occupied: b.occupied,
            ..Default::default()
        };
        for &(item, n) in &b.inventory {
            for _ in 0..n {
                if !insert(&mut t, item) {
                    break;
                }
            }
        }
        if b.inventory.is_empty() {
            // The legacy format lacks the subclass tail. Preserve its single
            // default ammunition delivery without inventing an infinite supply.
            if let Some(a) = crate::game::turrets::ammunition(b.block)
                .first()
                .filter(|a| a.item >= 0)
            {
                insert(&mut t, a.item);
            }
        }
        world.tiles.entry(key).or_insert(t);
    }
}

/// A queued round uses the live team and aim of the same building instance.
/// Demolition or replacement invalidates the original emitter.
pub(super) fn fire_scheduled(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta: f32,
    r: crate::state::weapons::ScheduledBarrel,
) -> bool {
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
    buildings(world, out, delta, power, false)
}

/// Projectors and point defense see the same physics index. Their order
/// decides whether a projectile is still in the group when either acts.
pub(crate) fn simulate_defenses(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta: f32,
    power: &std::collections::HashMap<i32, f32>,
) -> bool {
    buildings(world, out, delta, power, true)
}

fn buildings(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta: f32,
    power: &std::collections::HashMap<i32, f32>,
    projectors: bool,
) -> bool {
    use crate::game::{building::FORCE, content::block_stats, turrets::combat_turret};
    load_base_turrets(world);
    let mut idle = HashMap::new();
    let live: HashMap<_, _> = world
        .tiles
        .iter()
        .filter(|t| block_stats(t.block).update)
        .map(|t| {
            if let Some(inactive) = crate::network::buildings::activity::idle(&t) {
                idle.insert(*t.key(), inactive);
            }
            (*t.key(), (t.generation, t.block))
        })
        .collect();
    let keys: Vec<_> = world
        .game_state
        .extras
        .buildings
        .lock()
        .advance(&live, &idle, delta)
        .iter()
        .filter_map(|&(key, age)| {
            let block = live.get(&key)?.1;
            (combat_turret(block) || (projectors && block == FORCE.block))
                .then_some((key, age, block))
        })
        .collect();
    let mut changed = false;
    let mut shots = None;
    for (key, age, block) in keys {
        let Some(tile) = world
            .tiles
            .get(&key)
            .filter(|t| t.generation == age && t.block == block)
            .map(|t| t.clone())
        else {
            continue;
        };
        let energy = power.get(&key).copied().unwrap_or(0.0);
        changed |= if block == FORCE.block {
            let contacts = shots.get_or_insert_with(|| super::contacts::order(world));
            super::force::step(world, out, tile, delta, energy, contacts)
        } else if let Some(spec) = crate::game::turrets::support(tile.block) {
            defense::step(world, out, tile, spec, delta, energy)
        } else {
            driver::step(world, out, tile, delta, driver::Phase::Building(energy))
        };
    }
    changed
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod support_tests;
