//! Unit collision, terrain, effective stats and missile controllers.

#[cfg(test)]
mod legacy;
#[cfg(test)]
pub(crate) use legacy::*;

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use crate::logic::*;
use crate::network::buildings::placement as building_placement;
use crate::network::combat::projectiles::*;
use crate::network::economy::*;
use crate::network::protocol::*;
use crate::network::units::*;
use crate::network::world::*;
use dashmap::DashMap;

use crate::network::buildings::construction::collision_block;
use crate::network::buildings::snapshot::dynamic_tile_health;
use crate::network::combat::enemy::{base_building_at, navigation_index};
use crate::network::units::unit_orders::unit_build_speed;

pub(crate) fn unit_collision_layer(unit: &EnemyUnit) -> u8 {
    collision_layer_at(unit.unit_type, unit.elevation)
}

pub(crate) fn collision_layer_at(kind: i16, elevation: f32) -> u8 {
    let movement = crate::game::content::unit_movement(kind);
    if movement.allow_leg_step && movement.leg_physics_layer {
        1
    } else if !unit_is_grounded(elevation) {
        2
    } else {
        0
    }
}

pub(crate) fn collision_position_passable(
    world: &DynamicWorld,
    unit: &EnemyUnit,
    x: f32,
    y: f32,
) -> bool {
    passable_at(world, unit.unit_type, unit.elevation, x, y)
}

pub(crate) fn passable_at(world: &DynamicWorld, kind: i16, elevation: f32, x: f32, y: f32) -> bool {
    use crate::game::content::{block_navigation, building_check_solid, unit_movement};
    use crate::network::combat::enemy::{tile_is_leg_solid, world_to_tile};
    let movement = unit_movement(kind);
    if (elevation >= 0.09 && !movement.allow_leg_step)
        || crate::game::unit_types::unit_stats(kind).is_some_and(|stats| !stats.ground_solidity)
    {
        return true;
    }
    let (tile_x, tile_y) = (world_to_tile(x), world_to_tile(y));
    let Some(index) = navigation_index(world, tile_x, tile_y) else {
        return false;
    };
    let position = (tile_x << 16) | (tile_y as u16 as i32);
    let floor_id = crate::network::combat::floor_at_tile(world, tile_x, tile_y);
    let (block, solid) = collision_block(world, position).unwrap_or_else(|| {
        let block = base_building_at(world, position).map_or_else(
            || world.base_blocks.get(index).copied().unwrap_or(0),
            |building| building.block,
        );
        (block, building_check_solid(block, false))
    });
    if movement.allow_leg_step {
        return !tile_is_leg_solid(
            block,
            floor_id,
            world.tile_data.get(index).copied().unwrap_or(0),
        );
    }
    let floor = block_navigation(floor_id);
    !floor.solid && !solid && (!movement.naval || floor.liquid)
}

/// Navigation fields only depend on solid building occupancy/health. Belts,
/// routers, power blocks and other non-solid machines must not invalidate a
/// full-map Dijkstra field every time a large plan finishes.
pub(crate) fn invalidate_navigation_for_block(world: &DynamicWorld, block: i16) {
    if crate::game::content::block_navigation(block).solid || matches!(block, 228 | 229 | 239) {
        world.navigation_revision.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn damaged_allied_building_target(
    world: &DynamicWorld,
    team: u8,
    x: f32,
    y: f32,
    range: f32,
) -> Option<(i32, f32, f32)> {
    let mut seen = HashSet::new();
    let dynamic = world
        .tiles
        .iter()
        .filter_map(|tile| {
            if tile.block == 0
                || crate::network::buildings::construction::is_construct_block(tile.block)
                || tile.team != team
                || building_heal_suppressed(world, tile.position, tile.block)
                || !seen.insert(tile.position)
            {
                return None;
            }
            let maximum = crate::game::content::block_health(tile.block);
            let health = dynamic_tile_health(&tile);
            let offset = if crate::game::content::block_size(tile.block).is_multiple_of(2) {
                4.0
            } else {
                0.0
            };
            let target_x = (tile.position >> 16) as i16 as f32 * 8.0 + offset;
            let target_y = tile.position as i16 as f32 * 8.0 + offset;
            let distance = (target_x - x).hypot(target_y - y);
            (health < maximum && distance <= range).then_some((
                distance,
                tile.position,
                target_x,
                target_y,
            ))
        })
        .collect::<Vec<_>>();
    let base = world
        .base_buildings
        .iter()
        .filter_map(|building| {
            if building.team != team
                || building_heal_suppressed(world, building.position, building.block)
                || !seen.insert(building.position)
            {
                return None;
            }
            let maximum = crate::game::content::block_health(building.block);
            let offset = if crate::game::content::block_size(building.block).is_multiple_of(2) {
                4.0
            } else {
                0.0
            };
            let target_x = (building.position >> 16) as i16 as f32 * 8.0 + offset;
            let target_y = building.position as i16 as f32 * 8.0 + offset;
            let distance = (target_x - x).hypot(target_y - y);
            (building.health < maximum && distance <= range).then_some((
                distance,
                building.position,
                target_x,
                target_y,
            ))
        })
        .collect::<Vec<_>>();
    dynamic
        .into_iter()
        .chain(base)
        .min_by(|left, right| left.0.total_cmp(&right.0).then(left.1.cmp(&right.1)))
        .map(|(_, position, target_x, target_y)| (position, target_x, target_y))
}

pub(crate) fn boost_properties(unit_type: i16) -> Option<(f32, f32, f32)> {
    crate::game::unit_types::unit_stats(unit_type)
        .filter(|s| s.can_boost && !crate::game::content::unit_movement(unit_type).flying)
        .map(|s| (s.boost_multiplier, s.rise_speed, s.descent_speed))
}

pub(crate) fn effective_unit_damage_multiplier(unit: &EnemyUnit) -> f32 {
    crate::network::units::StatusContainer::status_aggregate(unit).damage
}

pub(crate) fn effective_unit_speed(unit: &EnemyUnit) -> f32 {
    effective_unit_speed_on_floor(unit, None)
}

/// The movement component determines the terrain multiplier. A naval
/// unit gets its speed bonus except on explicitly shallow floors. Crawlers
/// use their own deep-water multiplier and hovering units ignore the floor.
pub(crate) fn effective_unit_speed_on_floor(unit: &EnemyUnit, floor: Option<i16>) -> f32 {
    speed_on_floor(unit, floor, false)
}

pub(crate) fn player_strafe(unit_type: i16, rotation: f32, velocity: (f32, f32)) -> f32 {
    let maximum = crate::game::unit_types::unit_stats(unit_type).map_or(1., |s| s.strafe_penalty);
    let direction = crate::game::arc_angle(velocity.0, velocity.1);
    1. + (maximum - 1.) * (crate::game::angle_distance(direction, rotation) / 180.)
}

pub(crate) fn player_speed(world: &DynamicWorld, unit: &EnemyUnit) -> f32 {
    let floor = terrain::movement_floor(world, unit.x, unit.y);
    let speed = speed_on_floor(unit, Some(floor), true);
    speed * ground_slowdown(world, unit)
}

fn speed_on_floor(unit: &EnemyUnit, floor: Option<i16>, player: bool) -> f32 {
    use crate::game::content::{block_stats, floor_speed_multiplier};
    let Some(stats) = crate::game::unit_types::unit_stats(unit.unit_type) else {
        return unit.move_speed * unit.status_aggregate().speed;
    };
    let floor = if unit.elevation >= 0.09 || (stats.hovering && !stats.crawl && !stats.water_move) {
        0
    } else {
        floor.unwrap_or(0)
    };
    let on = block_stats(floor);
    let terrain = if stats.water_move {
        if on.shallow {
            1.0
        } else {
            1.3
        }
    } else {
        let base = if stats.crawl && on.drown_time > 0.0 {
            0.45
        } else {
            floor_speed_multiplier(floor)
        };
        if stats.floor_multiplier == 1.0 || base == 1.0 {
            base
        } else {
            f64::from(base).powf(f64::from(stats.floor_multiplier)) as f32
        }
    };
    let boost = if stats.can_boost {
        1.0 + (stats.boost_multiplier - 1.0) * unit.elevation
    } else {
        1.0
    };
    let strafe = if player && !unit_is_grounded(unit.elevation) {
        player_strafe(
            unit.unit_type,
            unit.rotation,
            (unit.velocity_x, unit.velocity_y),
        )
    } else {
        1.
    };
    unit.move_speed * strafe * boost * (terrain * unit.status_aggregate().speed)
}

pub(crate) fn terrain_speed(world: &DynamicWorld, unit: &EnemyUnit) -> f32 {
    let floor = if unit.elevation >= 0.09 {
        0
    } else {
        terrain::movement_floor(world, unit.x, unit.y)
    };
    effective_unit_speed_on_floor(unit, Some(floor)) * ground_slowdown(world, unit)
}

fn ground_slowdown(world: &DynamicWorld, unit: &EnemyUnit) -> f32 {
    if crate::game::unit_types::unit_stats(unit.unit_type)
        .is_some_and(|stats| stats.tank || stats.crawl)
    {
        world
            .game_state
            .extras
            .ground_contacts
            .get(&unit.id)
            .map_or(1.0, |state| state.slowdown)
    } else {
        1.
    }
}

pub(crate) fn terrain_drag(world: &DynamicWorld, unit: &EnemyUnit) -> f32 {
    let floor_drag = if unit_is_grounded(unit.elevation) {
        crate::game::content::floor_drag_multiplier(terrain::movement_floor(world, unit.x, unit.y))
    } else {
        1.0
    };
    floor_drag * unit.status_aggregate().drag * world.wave_rules.read().drag_multiplier
}

pub(crate) fn effective_unit_reload_delta(unit: &EnemyUnit, delta_ticks: f32) -> f32 {
    let agg = crate::network::units::StatusContainer::status_aggregate(unit);
    delta_ticks.max(0.0) * agg.reload
}

/// 159.7 UnitEntity.canShoot: disarmed and airborne boost units cannot fire.
pub(crate) fn unit_can_shoot(unit: &EnemyUnit) -> bool {
    !crate::network::units::StatusContainer::status_aggregate(unit).disarmed
        && !(boost_properties(unit.unit_type).is_some() && unit.elevation >= 0.09)
}

/// Official `BuilderComp` `type.buildSpeed * buildSpeedMultiplier`.
pub(crate) fn effective_unit_build_speed(unit: &EnemyUnit) -> Option<f32> {
    let base = unit_build_speed(unit.unit_type)?;
    Some(base * crate::network::units::StatusContainer::status_aggregate(unit).build_speed)
}

pub(crate) fn unit_hit_size(unit_type: i16) -> f32 {
    let size = crate::game::content::unit_movement(unit_type).hit_size;
    if size > 0.0 {
        size
    } else {
        8.0
    }
}

/// MissileAI has a forward-flight controller, not GroundAI/CommandAI pursuit.
/// Velocity integration precedes steering; owner loss leaves the last heading.
pub(crate) fn simulate_missile_units(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta: f32,
) -> bool {
    let mut changed = false;
    // Simultaneous detonations share the random generator. Observe group
    // order and re-read each live body after earlier impacts.
    for id in world.active_unit_ids() {
        let Some(missile) = world
            .enemies
            .get(&id)
            .filter(|u| u.entity_class == 39)
            .map(|u| u.clone())
        else {
            continue;
        };
        changed = true;
        missile_turn(world, out, delta, missile);
    }
    changed
}

pub(crate) fn missile_turn(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta: f32,
    mut missile: EnemyUnit,
) {
    let Some(spec) = crate::game::unit_types::unit_missile_spec(missile.unit_type) else {
        return;
    };
    let intent = super::guidance::intent(world, &missile);
    let unit_type = missile.unit_type;
    crate::network::units::integrate_unit_velocity_drag(
        &mut missile,
        unit_type,
        delta,
        world.wave_rules.read().drag_multiplier,
    );
    // MissileAI inherits the flight visuals step. Wobble changes the
    // actual impact position, and prefRotation follows the dragged velocity.
    crate::network::units::steering::visuals(world, &mut missile, None, delta);
    let mut clock = missile.timed_kill();
    let elapsed = clock.age;
    if elapsed >= spec.homing_delay {
        if let Some(MissileIntent {
            aim: (x, y),
            alive: true,
        }) = intent
        {
            let desired = crate::game::arc_angle(x - missile.x, y - missile.y);
            crate::network::units::steering::look(&mut missile, desired, delta);
        }
    }
    let acceleration = if spec.acceleration_time > 0.0 {
        (elapsed / spec.acceleration_time).min(1.0).powi(2)
    } else {
        1.0
    };
    let speed = effective_unit_speed(&missile) * acceleration;
    let radians = missile.rotation.to_radians();
    crate::network::units::logic_move_at(
        &mut missile,
        crate::game::arc_cos(radians) * speed,
        crate::game::arc_sin(radians) * speed,
        delta,
    );
    let position =
        ((super::world_to_tile(missile.x)) << 16) | (super::world_to_tile(missile.y) as u16 as i32);
    // Aiming at a belt makes it eligible at acquisition. Passing
    // over it between scans only detonates if it is the current lock.
    // MissileAI samples Arc time, which can round in either direction,
    // and begins with a ready interval. Import old checkpoint countdowns
    // relative to the previous turn.
    let now = *world.game_state.simulation_time.read();
    let scan = clock
        .scan_time
        .get_or_insert(if missile.missile_retarget > 0. {
            (now - delta) - (4. - missile.missile_retarget)
        } else {
            now - 5.
        });
    if super::aim::command::support::due(scan, now, 4.) {
        let aimed = intent.and_then(|i| {
            let (x, y) = i.aim;
            let key = (super::world_to_tile(x) << 16) | (super::world_to_tile(y) as u16 as i32);
            super::targeting::at_tile(world, key).map(|s| s.pos)
        });
        missile.missile_target = missile_proximity_target(world, &missile, spec, aimed)
            .map(|hit| super::targeting::lock_on(world, hit));
    }
    let target = missile
        .missile_target
        .and_then(|lock| super::targeting::command_lock(world, missile.team, lock));
    if target.is_none()
        && missile
            .missile_target
            .take()
            .is_some_and(|lock| !super::targeting::lock_present(world, lock))
    {
        // Resetting the interval with -1 puts its origin one tick ahead.
        // A subsequent sub-tick step observes a clock rewind.
        *scan = now + 1.;
    }
    missile.missile_retarget = (4. - (now - *scan)).max(0.);
    let proximity = unit_can_shoot(&missile)
        && target.is_some_and(|t| {
            crate::game::within(
                missile.x,
                missile.y,
                t.point.0,
                t.point.1,
                spec.weapon_range + t.radius,
            )
        });
    let contact = spec.target_ground
        && super::targeting::at_tile(world, position).is_some_and(|building| {
            building.team != missile.team
                && (!crate::game::content::block_under_bullets(building.block)
                    || missile
                        .missile_target
                        .is_some_and(|lock| lock.hit == building.id()))
        });
    // TimedKill runs last. Include the final displacement in the
    // explosion and expose the pre-update age to homing and acceleration.
    let expired = clock.advance(&mut missile, delta);
    let id = missile.id;
    world.enemies.insert(id, missile);
    if expired || contact || proximity {
        super::kill_enemy(world, out, id);
    }
}

pub(crate) fn missile_proximity_target(
    world: &DynamicWorld,
    missile: &EnemyUnit,
    spec: crate::game::unit_types::MissileSpec,
    aimed: Option<i32>,
) -> Option<ProjectileHit> {
    let range = spec.target_range;
    let unit = super::targeting::enemy_unit(
        world,
        missile.team,
        spec.target_air,
        spec.target_ground,
        |u, _, target| {
            let dx = target.point.0 - missile.x;
            let dy = target.point.1 - missile.y;
            // The unit tree first intersects a square. Only then does
            // closestEnemy subtract the full hit size squared from the cost.
            if u.entity_class == 39
                || dx.abs() >= range + target.radius
                || dy.abs() >= range + target.radius
            {
                return None;
            }
            let cost = dx * dx + dy * dy - (target.radius * 2.).powi(2);
            (cost < range * range).then_some(cost)
        },
    );
    if unit.is_some() || !spec.target_ground || missile.team == 0 {
        return unit;
    }
    super::targeting::building_matching(
        world,
        missile.team,
        (missile.x, missile.y),
        range,
        false,
        |building| {
            !crate::game::content::block_under_bullets(building.block)
                || aimed == Some(building.pos)
        },
    )
    .map(|building| building.id())
}
