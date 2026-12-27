//! Build-tower construction assist and
//! Erekir cargo loader/unload-point logistics (audit H3 / M1).

use crate::network::buildings::construction::building_world_center as tile_center;
use crate::network::wire::encode::encode_assembler_drone_spawned_frame;
use crate::network::world::*;
use crate::network::{
    outbound::FrameEmit,
    units::{integrate_world_velocity, spawn_unit_world, steering, tether},
};
use std::collections::HashMap;

const BUILD_TOWER: i16 = 252;
const BUILD_TOWER_RANGE: f32 = 200.0;
const BUILD_TOWER_SPEED: f32 = 1.5;
const ASSEMBLY_DRONE: i16 = 63;
const ASSEMBLER_BLOCKS: std::ops::RangeInclusive<i16> = 393..=395;
const ASSEMBLER_DRONES_CREATED: usize = 4;
const ASSEMBLER_DRONE_CONSTRUCT_TIME: f32 = 60.0 * 4.0;
const ASSEMBLER_AREA_SIZE: f32 = 13.0;
const ASSEMBLER_AI_MOVE_RANGE: f32 = 1.0;
const ASSEMBLER_AI_LOOK_RANGE: f32 = 5.0;

fn efficiency_at(power: &HashMap<i32, f32>, position: i32) -> f32 {
    power.get(&position).copied().unwrap_or(0.0).clamp(0.0, 1.0)
}

/// BuildTurret (252): contribute construction work to in-range pending builds
/// of the same team (`buildSpeed` 1.5, range 200).
pub(crate) fn simulate_build_towers(
    world: &DynamicWorld,
    delta_ticks: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    let keys: Vec<i32> = world
        .tiles
        .iter()
        .filter(|tile| {
            tile.block == BUILD_TOWER
                && tile.enabled
                && !super::building_heal_suppressed(world, tile.position, tile.block)
        })
        .map(|tile| *tile.key())
        .collect();
    let mut changed = false;
    for key in keys {
        let Some(snapshot) = world.tiles.get(&key).map(|tile| tile.clone()) else {
            continue;
        };
        let efficiency = efficiency_at(power, key);
        if efficiency <= 0.0 {
            continue;
        }
        let (cx, cy) = tile_center(snapshot.position, snapshot.block);
        let scale = snapshot.modifiers.time_scale;
        // PendingBuild.remaining_ticks is initialized so a 0.5-speed builder
        // contributes `delta` per tick (unit_construction_work).
        let work = BUILD_TOWER_SPEED / 0.5 * efficiency * delta_ticks.max(0.0) * scale;
        let pending: Vec<i32> = world
            .pending_builds
            .iter()
            .filter(|build| {
                if build.team != snapshot.team {
                    return false;
                }
                let bx = ((build.position >> 16) as i16 as f32) * 8.0;
                let by = (build.position as i16 as f32) * 8.0;
                (bx - cx).hypot(by - cy) <= BUILD_TOWER_RANGE
            })
            .map(|build| *build.key())
            .collect();
        for position in pending {
            if let Some(mut build) = world.pending_builds.get_mut(&position) {
                build.remaining_ticks = (build.remaining_ticks - work).max(0.0);
                changed = true;
            }
        }
        // BuildTurret's hidden builder unit also repairs damaged allied
        // buildings in range (Unit.updateBuildLogic -> repair).
        let damaged: Vec<i32> = world
            .tiles
            .iter()
            .filter(|tile| {
                if tile.team != snapshot.team || tile.health <= 0.0 {
                    return false;
                }
                let max = crate::game::content::block_health(tile.block);
                if tile.health + 0.001 >= max {
                    return false;
                }
                let (bx, by) = tile_center(tile.position, tile.block);
                (bx - cx).hypot(by - cy) <= BUILD_TOWER_RANGE
            })
            .map(|tile| *tile.key())
            .collect();
        for position in damaged {
            if let Some(mut tile) = world.tiles.get_mut(&position) {
                let max = crate::game::content::block_health(tile.block);
                let next = (tile.health + work * 0.5).min(max);
                if next > tile.health {
                    tile.health = next;
                    changed = true;
                }
            }
        }
    }
    changed
}

// The unit group integrates last tick's velocity and follows the previous
// slot. The building then discards dead units, assigns slots and measures
// the positioned fraction, including any replacement drones.
fn fly_assembler_drone(world: &DynamicWorld, out: &dyn FrameEmit, id: i32, dt: f32) -> bool {
    let Some(mut u) = world.enemies.get(&id).map(|u| u.clone()) else {
        return false;
    };
    let before = (u.x, u.y, u.velocity_x, u.velocity_y, u.rotation);
    let drag = crate::network::combat::terrain_drag(world, &u);
    integrate_world_velocity(world, out, &mut u, dt, drag);
    steering::visuals(world, &mut u, None, dt);
    if let Some((x, y, angle)) = u.tether.as_deref().and_then(|b| b.assembly) {
        if x != 0. || y != 0. {
            steering::approach(world, &mut u, (x, y), ASSEMBLER_AI_MOVE_RANGE, 3., true, dt);
        }
        let dx = u.x - x;
        let dy = u.y - y;
        if dx * dx + dy * dy < ASSEMBLER_AI_LOOK_RANGE * ASSEMBLER_AI_LOOK_RANGE {
            steering::look(&mut u, angle, dt);
        }
    }
    let Some(mut live) = world
        .enemies
        .get_mut(&id)
        .filter(|a| a.unit_type == ASSEMBLY_DRONE)
    else {
        return false;
    };
    live.x = u.x;
    live.y = u.y;
    live.velocity_x = u.velocity_x;
    live.velocity_y = u.velocity_y;
    live.rotation = u.rotation;
    before != (u.x, u.y, u.velocity_x, u.velocity_y, u.rotation)
}

fn set_unit_elevation(world: &DynamicWorld, id: i32, elevation: f32) {
    if let Some(mut unit) = world.enemies.get_mut(&id) {
        unit.elevation = elevation;
    }
}

fn assembler_spawn_point(tile: &DynamicTile) -> (f32, f32) {
    super::factories::factory_unit_spawn_position(tile)
}

fn assembler_drone_slot(spawn_x: f32, spawn_y: f32, index: usize) -> (f32, f32, f32) {
    let angle = index as f32 * 90.0 + 45.0;
    let offset = ASSEMBLER_AREA_SIZE / 2.0 * std::f32::consts::SQRT_2 * 8.0;
    // Vec2.trns converts to radians. In the last two quadrants its
    // rounded radians select a different table entry from Angles.trnsx.
    let r = angle.to_radians();
    let (dx, dy) = (
        crate::game::arc_cos(r) * offset,
        crate::game::arc_sin(r) * offset,
    );
    (spawn_x + dx, spawn_y + dy, angle + 180.)
}

/// UnitAssembler progress uses only drones satisfying AssemblerAI.inPosition
/// (160.5): within 10 world units of the assigned slot and 15 degrees of its
/// target angle. Movement's tighter arrival/look ranges are independent.
pub(crate) fn assembler_positioned_drone_fraction(
    world: &DynamicWorld,
    assembler: &DynamicTile,
) -> f32 {
    let drones: Vec<EnemyUnit> = world
        .assembler_drone_ids(assembler.position)
        .into_iter()
        .filter_map(|id| world.enemies.get(&id).map(|unit| unit.clone()))
        .filter(|unit| {
            unit.unit_type == ASSEMBLY_DRONE && unit.health > 0.0 && unit.team == assembler.team
        })
        .collect();
    let (spawn_x, spawn_y) = assembler_spawn_point(assembler);
    let positioned = drones
        .iter()
        .take(ASSEMBLER_DRONES_CREATED)
        .enumerate()
        .filter(|(index, unit)| {
            let (x, y, angle) = assembler_drone_slot(spawn_x, spawn_y, *index);
            let dx = unit.x - x;
            let dy = unit.y - y;
            dx * dx + dy * dy < 100. && crate::game::angle_distance(unit.rotation, angle) <= 15.
        })
        .count();
    positioned as f32 / ASSEMBLER_DRONES_CREATED as f32
}

/// AssemblerAI for assembly-drone units tethered to UnitAssembler 393-395.
/// Spawns up to `dronesCreated` (4) drones on the official 240-tick construct
/// timer and flies each to its perimeter slot (`targetPos` / `targetAngle`).
/// The factory sibling queries the positioned fraction for production.
pub(crate) fn simulate_assembler_drones(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    delta_ticks: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    let mut assemblers: Vec<DynamicTile> = world
        .tiles
        .iter()
        .filter(|tile| ASSEMBLER_BLOCKS.contains(&tile.block))
        .map(|tile| tile.value().clone())
        .collect();
    let mut changed = false;
    assemblers.sort_unstable_by_key(|t| (t.generation, t.position));
    let mut live_positions = std::collections::HashSet::new();
    for assembler in assemblers {
        live_positions.insert(assembler.position);
        changed |= tick_assembler_drones(world, out, &assembler, delta_ticks, power);
    }
    let stale_keys: Vec<i32> = world
        .game_state
        .extras
        .assembler_drones
        .lock()
        .keys()
        .copied()
        .filter(|position| !live_positions.contains(position))
        .collect();
    for position in stale_keys {
        let ids = world
            .game_state
            .extras
            .assembler_drones
            .lock()
            .remove(&position)
            .map(|bind| bind.unit_ids)
            .unwrap_or_default();
        for id in ids {
            world.game_state.extras.queue_unit_kill(id);
            changed = true;
        }
    }
    changed
}

fn tick_assembler_drones(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    assembler: &DynamicTile,
    delta_ticks: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    if assembler.team == 0 {
        let ids = {
            let mut binds = world.game_state.extras.assembler_drones.lock();
            binds
                .remove(&assembler.position)
                .map(|bind| bind.unit_ids)
                .unwrap_or_default()
        };
        let any = !ids.is_empty();
        for id in ids {
            world.game_state.extras.queue_unit_kill(id);
        }
        return any;
    }
    let mut bind = {
        let mut binds = world.game_state.extras.assembler_drones.lock();
        binds.remove(&assembler.position).unwrap_or_default()
    };
    let mut changed = false;
    bind.unit_ids.retain(|&id| {
        if !tether::claim(world, assembler, id, ASSEMBLY_DRONE) {
            changed = true;
            return false;
        }
        changed |= fly_assembler_drone(world, out, id, delta_ticks);
        true
    });
    let efficiency = if assembler.enabled {
        efficiency_at(power, assembler.position)
    } else {
        0.
    };
    let build_speed = world.wave_rules.read().unit_build_speed_for(assembler.team);
    if bind.unit_ids.len() < ASSEMBLER_DRONES_CREATED && efficiency > 0.0 {
        changed = true;
        bind.progress += delta_ticks.max(0.0)
            * assembler.modifiers.time_scale
            * build_speed.max(0.0)
            * efficiency
            / ASSEMBLER_DRONE_CONSTRUCT_TIME;
        if bind.progress >= 1.0 {
            let (cx, cy) = tile_center(assembler.position, assembler.block);
            if let Some(id) = spawn_unit_world(world, ASSEMBLY_DRONE, assembler.team, cx, cy, 90.0)
            {
                set_unit_elevation(world, id, 1.0);
                tether::claim(world, assembler, id, ASSEMBLY_DRONE);
                bind.unit_ids.push(id);
                // Call.assemblerDroneSpawned invokes droneSpawned on the
                // server too, resetting the per-drone construction timer.
                bind.progress = 0.0;
                if let Ok(frame) = encode_assembler_drone_spawned_frame(assembler.position, id) {
                    world.game_state.extras.queue_call(frame);
                }
                changed = true;
            }
        }
    } else if bind.unit_ids.len() >= ASSEMBLER_DRONES_CREATED {
        bind.progress = 0.0;
    }
    let (spawn_x, spawn_y) = assembler_spawn_point(assembler);
    for (index, id) in bind.unit_ids.iter().copied().enumerate() {
        if let Some(mut unit) = world.enemies.get_mut(&id) {
            if let Some(link) = unit.tether.as_deref_mut() {
                link.assembly = Some(assembler_drone_slot(spawn_x, spawn_y, index));
            }
        }
    }
    world
        .game_state
        .extras
        .assembler_drones
        .lock()
        .insert(assembler.position, bind);
    changed
}

pub(crate) fn simulate_repair_and_cargo(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    delta_ticks: f32,
    power: &HashMap<i32, f32>,
) -> bool {
    let mut changed = false;
    changed |= super::stations::advance(world, delta_ticks, power);
    changed |= simulate_build_towers(world, delta_ticks, power);
    changed |= crate::network::units::tether::prune(world, out);
    changed |= crate::network::buildings::dummy::advance(world, out, delta_ticks);
    changed |= crate::network::units::cargo::advance(world, out, delta_ticks);
    changed |= super::loader::advance(world, out, delta_ticks, power);
    changed |= super::loader::unload_points(world, delta_ticks);
    changed |= simulate_assembler_drones(world, out, delta_ticks, power);
    changed
}

#[cfg(test)]
mod flight_tests;
