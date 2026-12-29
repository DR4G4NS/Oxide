//! Support simulation: shock mines, radar,
//! oct/quasar/tecta fields, navanax suppression, overdrives, force projectors
//! and projectile-hit handling. Economy facade re-exports through
//! crate::network::economy::*.

use super::*;

pub(crate) fn lerp_delta(current: f32, target: f32, rate: f32, delta_ticks: f32) -> f32 {
    let alpha = (rate * delta_ticks).clamp(0., 1.);
    current + (target - current) * alpha
}

pub(crate) fn update_sensor(
    world: &DynamicWorld,
    key: i32,
    generation: u64,
    delta: f32,
    power: f32,
) -> bool {
    let Some(mut live) = world
        .tiles
        .get_mut(&key)
        .filter(|t| t.generation == generation)
    else {
        return false;
    };
    let efficiency = if live.enabled {
        power.clamp(0., 1.)
    } else {
        0.
    };
    match live.block {
        244 => shield_wall(&mut live, delta, efficiency),
        251 => radar(&mut live, delta, efficiency),
        _ => false,
    }
}

/// Radar discovery persists at full progress. Losing power shrinks the
/// live field of view independently through the smoothed efficiency.
fn radar(tile: &mut DynamicTile, delta_ticks: f32, efficiency: f32) -> bool {
    use crate::network::buildings::data::BuildingData;
    let spec = crate::game::fog::block(tile.block);
    let (previous, mut announced) = match tile.building_data.as_deref() {
        Some(BuildingData::Radar { power, announced }) => (*power, *announced),
        _ => (1., 0.),
    };
    let smooth = lerp_delta(previous, efficiency, 0.05, delta_ticks);
    let radius = spec.radius * tile.production_progress * smooth;
    if (radius - announced).abs() >= 0.5 {
        announced = radius;
    }
    let before = tile.production_progress;
    let elapsed = delta_ticks * tile.modifiers.time_scale * efficiency;
    tile.production_progress = (before + elapsed / spec.discovery_time).clamp(0., 1.);
    if tile.transport_progress != efficiency
        || previous != smooth
        || before != tile.production_progress
        || !matches!(tile.building_data.as_deref(), Some(BuildingData::Radar{announced:old,..}) if *old==announced)
    {
        tile.transport_progress = efficiency;
        tile.building_data = Some(Box::new(BuildingData::Radar {
            power: smooth,
            announced,
        }));
        true
    } else {
        false
    }
}

fn shield_wall(wall: &mut DynamicTile, delta: f32, efficiency: f32) -> bool {
    let stats = crate::game::content::block_stats(244);
    let scale = wall.modifiers.time_scale;
    let previous = (
        wall.shield,
        wall.production_progress,
        wall.transport_progress,
    );
    wall.transport_progress = efficiency;
    if wall.production_progress > 0.0 {
        wall.production_progress -= delta;
    } else {
        wall.shield = (wall.shield + stats.regen_speed * (delta * scale * efficiency))
            .clamp(0.0, stats.shield_health);
    }
    previous
        != (
            wall.shield,
            wall.production_progress,
            wall.transport_progress,
        )
}

#[cfg(test)]
fn update_kind(
    world: &DynamicWorld,
    dt: f32,
    power: &std::collections::HashMap<i32, f32>,
    kind: i16,
) -> bool {
    let keys: Vec<_> = world
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed && t.block == kind)
        .map(|t| (t.position, t.generation))
        .collect();
    let mut changed = false;
    for (pos, age) in keys {
        changed |= update_sensor(world, pos, age, dt, power.get(&pos).copied().unwrap_or(0.));
    }
    changed
}
#[cfg(test)]
pub(crate) fn simulate_radars(
    world: &DynamicWorld,
    dt: f32,
    power: &std::collections::HashMap<i32, f32>,
) -> bool {
    update_kind(world, dt, power, 251)
}
#[cfg(test)]
pub(crate) fn simulate_shield_walls(
    world: &DynamicWorld,
    dt: f32,
    power: &std::collections::HashMap<i32, f32>,
) -> bool {
    update_kind(world, dt, power, 244)
}

pub(crate) const SHOCKWAVE_TOWER_BLOCK: i16 = crate::game::building::SHOCKWAVE.block;
pub(crate) const CYANOGEN_LIQUID: i16 = 10;

pub(crate) fn projectile_position(projectile: &Projectile) -> (f32, f32) {
    if let Some(motion) = projectile.motion {
        return (motion.x, motion.y);
    }
    let progress = if projectile.total_ticks <= 0.0001 {
        1.0
    } else {
        (1.0 - projectile.remaining_ticks / projectile.total_ticks).clamp(0.0, 1.0)
    };
    (
        projectile.source_x + (projectile.target_x - projectile.source_x) * progress,
        projectile.source_y + (projectile.target_y - projectile.source_y) * progress,
    )
}

pub(crate) const SHOCK_MINE_BLOCK: i16 = 250;

pub(crate) fn simulate_shock_mines(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
) -> bool {
    const COOLDOWN: f32 = 80.;
    let keys: Vec<_> = world
        .tiles
        .iter()
        .filter(|t| !t.modifiers.editor_placed)
        .filter(|tile| tile.block == SHOCK_MINE_BLOCK)
        .map(|tile| *tile.key())
        .collect();
    let mut changed = false;
    let mut armed = false;
    for key in keys {
        let Some(mut mine) = world
            .tiles
            .get_mut(&key)
            .filter(|tile| tile.block == SHOCK_MINE_BLOCK)
        else {
            continue;
        };
        if mine.production_progress > 0. {
            mine.production_progress = (mine.production_progress - delta_ticks).max(0.);
            changed = true;
        }
        armed |= mine.enabled && mine.production_progress == 0.;
    }
    if !armed || *world.game_state.simulation_time.read() < COOLDOWN {
        return changed;
    }

    // Unit contacts consume the random stream in unit group order. Two
    // contacts at the same position in one tick share the mine's timer.
    for id in world.active_unit_ids() {
        let Some((tx, ty, unit_team)) = world
            .enemies
            .get(&id)
            .filter(|u| {
                u.health > 0.
                    && crate::network::units::unit_is_grounded(u.elevation)
                    && !crate::game::content::unit_hovering(u.unit_type)
            })
            .map(|u| (world_to_tile(u.x), world_to_tile(u.y), u.team))
        else {
            continue;
        };
        if !(0..world.width).contains(&tx) || !(0..world.height).contains(&ty) {
            continue;
        }
        let key = (tx << 16) | ty;
        let team = {
            let Some(mut mine) = world.tiles.get_mut(&key).filter(|tile| {
                tile.block == SHOCK_MINE_BLOCK
                    && tile.enabled
                    && tile.production_progress == 0.
                    && tile.team != unit_team
            }) else {
                continue;
            };
            mine.production_progress = COOLDOWN;
            mine.team
        };
        crate::network::combat::shock_mine_lightning(
            world,
            out,
            team,
            tx as f32 * 8.,
            ty as f32 * 8.,
        );
        // Wear is ordinary building damage, including team health modifiers,
        // recent damage for repair beams and ghost plans on destruction.
        apply_enemy_direct_damage(world, out, Some(key), false, 7.);
        changed = true;
    }
    changed
}

pub(crate) fn building_time_scale(world: &DynamicWorld, position: i32) -> f32 {
    world
        .tiles
        .get(&position)
        .map_or(1.0, |tile| tile.modifiers.time_scale)
}

pub(crate) fn block_can_emp_boost(block: i16) -> bool {
    let stats = crate::game::content::block_stats(block);
    stats.has_power && stats.can_overdrive
}

pub(crate) fn block_is_suppressable(block: i16) -> bool {
    crate::game::content::block_stats(block).suppressable
}

pub(crate) fn building_heal_suppressed(world: &DynamicWorld, position: i32, block: i16) -> bool {
    block_is_suppressable(block)
        && world
            .heal_suppression
            .get(&position)
            .is_some_and(|t| *t >= 0.0)
}

pub(crate) use crate::network::combat::abilities::suppress as simulate_navanax_suppression;

pub(crate) const FORCE_PROJECTOR_BLOCK: i16 = crate::game::building::FORCE.block;

pub(crate) fn segment_intersects_circle(
    start_x: f32,
    start_y: f32,
    end_x: f32,
    end_y: f32,
    center_x: f32,
    center_y: f32,
    radius: f32,
) -> bool {
    let dx = end_x - start_x;
    let dy = end_y - start_y;
    let length_sq = dx * dx + dy * dy;
    let t = if length_sq <= f32::EPSILON {
        0.0
    } else {
        (((center_x - start_x) * dx + (center_y - start_y) * dy) / length_sq).clamp(0.0, 1.0)
    };
    let closest_x = start_x + dx * t;
    let closest_y = start_y + dy * t;
    (closest_x - center_x).hypot(closest_y - center_y) <= radius
}

/// Official BulletComp.update -> tileRaycast: a projectile collides with the
/// first solid building whose tile footprint its source->current segment
/// crosses (or lands in), stopping there instead of flying to the original
/// target. Returns the hit building position and the impact point (tile
/// center). `hit_radius` is the bullet hitSize (default 4) plus a margin for
/// the building footprint.
#[allow(clippy::too_many_arguments)]
pub(crate) fn projectile_building_hit(
    world: &crate::network::world::DynamicWorld,
    source_x: f32,
    source_y: f32,
    current_x: f32,
    current_y: f32,
    team: u8,
    bullet_id: i16,
    hit_radius: f32,
) -> Option<(i32, f32, f32)> {
    // Continuous beams (61-64) and the rail (49) use their own ray/damage
    // logic and must not short-circuit here.
    if (61..=64).contains(&bullet_id) || bullet_id == 49 || bullet_id == 188 || bullet_id == 191 {
        return None;
    }
    // BulletComp.update tileRaycast: first enemy building whose tile the
    // segment crosses (audit M23). Circle tests remain as a hitSize fallback.
    for (tx, ty) in
        crate::engine::spatial::tiles_along_segment(source_x, source_y, current_x, current_y)
    {
        let packed = ((i32::from(tx)) << 16) | (ty as u16 as i32);
        let origin = world
            .tile_footprint
            .get(&packed)
            .map(|origin| *origin)
            .or_else(|| {
                world.tiles.get(&packed).and_then(|tile| {
                    (tile.block != 0 && tile.team != team).then_some(tile.position)
                })
            })
            .or_else(|| {
                world.tiles.iter().find_map(|tile| {
                    if tile.block == 0 || tile.team == team {
                        return None;
                    }
                    (tile.position == packed || tile.occupied.contains(&packed))
                        .then_some(tile.position)
                })
            });
        if let Some(position) = origin {
            if let Some(tile) = world.tiles.get(&position) {
                if tile.block != 0 && tile.team != team {
                    let corner_x = (tile.position >> 16) as i16 as f32 * 8.0;
                    let corner_y = tile.position as i16 as f32 * 8.0;
                    return Some((tile.position, corner_x, corner_y));
                }
            }
        }
    }
    let radius = hit_radius.max(1.0);
    let mut best: Option<(i32, f32, f32, f32)> = None; // (pos, dist, x, y)
    for tile in world.tiles.iter() {
        let t = tile.value();
        if t.block == 0 || t.team == team {
            continue;
        }
        let size = crate::game::content::block_size(t.block) as f32;
        // Building corner used by the impact-reached checks elsewhere, plus
        // the footprint center for the collision radius.
        let corner_x = (t.position >> 16) as i16 as f32 * 8.0;
        let corner_y = t.position as i16 as f32 * 8.0;
        let cx = corner_x + size * 4.0;
        let cy = corner_y + size * 4.0;
        let building_radius = size * 8.0 / 2.0 + radius;
        if !segment_intersects_circle(
            source_x,
            source_y,
            current_x,
            current_y,
            cx,
            cy,
            building_radius,
        ) {
            continue;
        }
        // distance from source to the building center along the segment
        let dist = (cx - source_x).hypot(cy - source_y);
        if best.as_ref().is_none_or(|(_, bd, _, _)| dist < *bd) {
            // Return the tile corner so the impact-reached checks elsewhere
            // (which compare against `pos >> 16 * 8`) match exactly.
            best = Some((t.position, dist, corner_x, corner_y));
        }
    }
    best.map(|(pos, _, x, y)| (pos, x, y))
}

#[derive(Clone, Copy)]
pub(crate) struct PowerRole {
    pub(crate) production: f32,
    pub(crate) demand: f32,
    pub(crate) inputs_ready: bool,
    pub(crate) node_range: f32,
    pub(crate) battery_capacity: f32,
}
