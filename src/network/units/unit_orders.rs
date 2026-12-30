//! Unit-orders domain. The listener adapter re-exports these through
//! crate::network::listener::*.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use crate::logic::*;
use crate::network::buildings::placement as building_placement;
use crate::network::combat::*;
use crate::network::economy::*;
use crate::network::protocol::*;
use crate::network::units::*;
use crate::network::world::*;
use dashmap::DashMap;

use crate::network::buildings::construction::dynamic_at;
use crate::network::combat::enemy::{base_building_at, navigation_index};
use crate::network::combat::unit_combat::{
    effective_unit_build_speed, invalidate_navigation_for_block,
};
use crate::network::wire::{
    broadcast_placement_power_configs, encode_block_snapshot, nearest_opposing_unit,
};

pub(crate) mod flow;
pub(crate) mod waypoint;

#[derive(Debug)]
pub(crate) struct PathfindResult {
    pub should_move: bool,
    pub dest_x: f32,
    pub dest_y: f32,
    pub next: Option<(i32, i32)>,
    pub unreachable: bool,
}

/// Short moves check the unit's tile collision box. Long moves only skip
/// the path search when the whole line has the minimum travel cost.
pub(crate) fn control_clear_line(
    world: &DynamicWorld,
    terrain: &[u32],
    from: (f32, f32),
    to: (f32, f32),
    size: f32,
    start_in_area: bool,
) -> bool {
    let dx = from.0 - to.0;
    let dy = from.1 - to.1;
    let near = dx * dx + dy * dy < 20.0 * 20.0;
    // For the long ray, both endpoints being inside the same rectangle
    // implies that every visited cell is inside. A short collision sweep
    // uses the physical terrain even when the unit is outside the area.
    (near || start_in_area) && control_ray(world, terrain, from, to, size, near)
}

fn control_ray(
    world: &DynamicWorld,
    terrain: &[u32],
    from: (f32, f32),
    to: (f32, f32),
    size: f32,
    near: bool,
) -> bool {
    let (mut x, mut y) = (world_to_tile(from.0), world_to_tile(from.1));
    let (tx, ty) = (world_to_tile(to.0), world_to_tile(to.1));
    let Some(start) = navigation_index(world, x, y) else {
        return false;
    };
    let (dx, dy) = ((tx - x).abs(), (ty - y).abs());
    let (sx, sy) = ((tx - x).signum(), (ty - y).signum());
    let mut balance = dx - dy;
    let limit = if near {
        let initial = terrain[start];
        if initial >= u32::MAX / 4 {
            50
        } else {
            (initial + 1).clamp(50, 7000)
        }
    } else {
        2
    };
    let half_width = (8.0 + (size * 0.66).min(7.8)) * 0.5;
    while let Some(index) = navigation_index(world, x, y) {
        if terrain[index] >= limit {
            return false;
        }
        if near {
            for (nx, ny) in [(x + 1, y), (x, y + 1), (x - 1, y), (x, y - 1)] {
                if navigation_index(world, nx, ny).is_some_and(|i| terrain[i] >= limit)
                    && segment_touches_tile(from, to, (nx, ny), half_width)
                {
                    return false;
                }
            }
        }
        if (x, y) == (tx, ty) {
            return true;
        }
        let twice = balance * 2;
        if twice > -dy {
            x += sx;
            balance -= dy;
        }
        if twice < dx {
            y += sy;
            balance += dx;
        }
    }
    false
}

fn segment_touches_tile(start: (f32, f32), end: (f32, f32), tile: (i32, i32), radius: f32) -> bool {
    let (mut enter, mut exit) = (0.0_f32, 1.0_f32);
    // Clip against the open rectangle. Round the edges in world space
    // before subtracting the origin, so sliding along a wall is tangent.
    for (a, b, cell) in [(start.0, end.0, tile.0), (start.1, end.1, tile.1)] {
        let center = (cell as f32 * 8. - radius) + radius;
        let low = center - radius;
        let high = center + radius;
        if a == b {
            if a <= low || a >= high {
                return false;
            }
            continue;
        }
        let inv = (b - a).recip();
        let t0 = (low - a) * inv;
        let t1 = (high - a) * inv;
        enter = enter.max(t0.min(t1));
        exit = exit.min(t0.max(t1));
        if enter >= exit {
            return false;
        }
    }
    true
}

pub(crate) fn unit_mining(world: &DynamicWorld, id: i32) -> bool {
    world
        .game_state
        .extras
        .logic_controls
        .get(&id)
        .is_some_and(|c| c.mine_tile.is_some())
        || world
            .unit_orders
            .get(&id)
            .map(|order| order.target_kind == 6)
            .unwrap_or(false)
}

/// Point-targeted logic fire and aim orders.
pub(crate) fn unit_logic_firing(world: &DynamicWorld, id: i32) -> bool {
    world
        .game_state
        .extras
        .logic_controls
        .get(&id)
        .is_some_and(|c| c.aim.is_some())
        || world
            .unit_orders
            .get(&id)
            .map(|order| matches!(order.target_kind, 7 | 8))
            .unwrap_or(false)
}

pub(crate) fn apply_ordered_unit_movement(
    world: &DynamicWorld,
    snapshot: &EnemyUnit,
    delta_ticks: f32,
) -> bool {
    drive_order(
        world,
        &crate::network::outbound::NOOP,
        snapshot,
        delta_ticks,
    )
}

pub(crate) fn drive_order(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    snapshot: &EnemyUnit,
    delta_ticks: f32,
) -> bool {
    let order = current_order(world, snapshot);
    drive_current(world, out, snapshot.clone(), order, delta_ticks)
}

/// Read the whole turn under one short guard. A later queue edit must
/// not require scanning the world while a unit_orders shard is locked.
pub(crate) fn current_order(world: &DynamicWorld, snapshot: &EnemyUnit) -> UnitOrder {
    world
        .unit_orders
        .get(&snapshot.id)
        .map(|o| o.clone())
        .unwrap_or_else(|| {
            fresh_command_order(snapshot.id, default_unit_command(snapshot.unit_type))
        })
}

pub(crate) fn drives_chassis(order: &UnitOrder) -> bool {
    order.command == 1 || (matches!(order.command, 0 | 5..=9) && order.rts_kind())
}

pub(crate) fn drive_current(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    snapshot: EnemyUnit,
    mut order: UnitOrder,
    delta_ticks: f32,
) -> bool {
    prune_invalid_queued_targets(world, &mut order);
    if order.command == 1 {
        return crate::network::combat::aim::command::support::repair(
            world,
            out,
            &snapshot,
            &order,
            delta_ticks,
        );
    }
    drives_chassis(&order)
        && crate::network::combat::aim::command::drive(world, out, snapshot, order, delta_ticks)
}

/// The controller sees Groups.unit, including player avatars. Copy only
/// the fields used at order reception. Payloads, inventory and weapon
/// runtime can be large and are irrelevant to air/ground eligibility.
pub(crate) struct OrderedUnit {
    // Group membership is sufficient to accept a packet. Only the
    // controller turn checks Healthc.isValid and drops a dead target.
    valid: bool,
    pub team: u8,
    pub elevation: f32,
    pub x: f32,
    pub y: f32,
}

pub(crate) fn order_target_unit(world: &DynamicWorld, id: i32) -> Option<OrderedUnit> {
    if let Some(u) = world.enemies.get(&id) {
        return Some(OrderedUnit {
            valid: u.health > 0.,
            team: u.team,
            elevation: u.elevation,
            x: u.x,
            y: u.y,
        });
    }
    if world
        .player_sessions
        .get(&id)
        .is_some_and(|s| s.controlled_unit == ControlledUnit::Core)
    {
        if let Some(p) = world.players.get(&id).filter(|p| !p.dead && p.health > 0.) {
            return Some(OrderedUnit {
                valid: true,
                team: p.team,
                elevation: 1.,
                x: p.x,
                y: p.y,
            });
        }
    }
    world
        .game_state
        .extras
        .destruction
        .lock()
        .visible_falls()
        .find(|w| w.unit.id == id)
        .map(|w| OrderedUnit {
            valid: w.controller_active,
            team: w.unit.team,
            elevation: w.elevation,
            x: w.unit.x,
            y: w.unit.y,
        })
}

/// A replacement at the same tile is a new Building instance. Invalidate
/// references while retiring the previous instance, before another order
/// can name the replacement. Leave their slots occupied until the normal
/// controller turn, including the queue's capacity and patrol semantics.
pub(crate) fn retire_order_target(world: &DynamicWorld, position: i32) {
    for mut order in world.unit_orders.iter_mut() {
        if order.target_kind == 1 && order.target_id == position {
            order.target_kind = UnitOrderTarget::RETIRED_BUILDING;
        }
        for next in &mut order.queue {
            if next.kind == 1 && next.id == position {
                next.kind = UnitOrderTarget::RETIRED_BUILDING;
            }
        }
    }
}

pub(crate) fn order_target_building_exists(world: &DynamicWorld, position: i32) -> bool {
    position != -1
        && (dynamic_at(world, position).is_some_and(|tile| tile.block != 0)
            || base_building_at(world, position).is_some())
}

pub(crate) fn ordered_opposing_building(
    world: &DynamicWorld,
    unit: &EnemyUnit,
    position: i32,
) -> Option<(i32, f32, f32)> {
    if let Some(tile) = dynamic_at(world, position) {
        return (tile.block != 0 && tile.team != unit.team).then_some((
            tile.position,
            (tile.position >> 16) as i16 as f32 * 8.0,
            tile.position as i16 as f32 * 8.0,
        ));
    }
    base_building_at(world, position).and_then(|building| {
        (building.team != unit.team).then_some((
            building.position,
            (building.position >> 16) as i16 as f32 * 8.0,
            building.position as i16 as f32 * 8.0,
        ))
    })
}

/// `CommandAI.finishPath()` restricted to the queue bookkeeping the port
/// models (CommandAI.java:412-486): drops the active target, pops the next
/// queue entry into it (Teamc -> `commandTarget`, Vec2 -> `commandPosition`,
/// CommandAI.java:465-471) and — while PATROLLING (stance bit 3) — re-queues
/// the previous targetPos as a plain POSITION (CommandAI.java:473-475:
/// `commandQueue.add(prev.cpy())` where `prev` is the Vec2 targetPos, never
/// the attack target).
pub(crate) fn advance_unit_order(world: &DynamicWorld, unit_id: i32) {
    let Some(mut order) = world.unit_orders.get_mut(&unit_id) else {
        return;
    };
    if order.queue.is_empty() {
        // Exhausted: `finishPath` leaves targetPos/attackTarget null, so
        // hasCommand() becomes false. Only RTS kinds release Command
        // authority; logic kinds 6-9 belong to the (later) LogicAI model
        // and stay untouched.
        let was_active_rts =
            order.rts_kind() && (order.target_kind != 0 || order.target_x.is_some());
        clear_order_active_target(&mut order);
        drop(order);
        world.game_state.extras.formation_slots.remove(&unit_id);
        if was_active_rts {
            release_command_control(world, unit_id);
        }
        return;
    }
    if order.command == 9 || order.stances & (1_u32 << 3) != 0 {
        if let (Some(x), Some(y)) = (order.target_x, order.target_y) {
            // prev is targetPos — a Vec2 — so the re-queued entry is a
            // position target, not the original attack target.
            order.queue.push(UnitOrderTarget {
                kind: 0,
                id: -1,
                x,
                y,
            });
        }
    }
    let next = order.queue.remove(0);
    let target = (next.x, next.y);
    // finishPath has consumed the previous position, even if the next
    // attack will only acquire a destination on the following turn.
    clear_order_active_target(&mut order);
    set_order_active_target(&mut order, next);
    drop(order);
    if let Some(team) = world.enemies.get(&unit_id).map(|u| u.team) {
        waypoint::snap(world, unit_id, team);
    }
    super::formation::retarget(world, unit_id, target);
}

/// `CommandAI.updateUnit`'s per-update queue invalidation
/// (CommandAI.java:136-139): `commandQueue.removeAll(e -> e instanceof
/// Healthc h && !h.isValid())`. Buildings (kind 1) are valid while their
/// tile still holds the building (`Building.isValid`), units (kind 2) while
/// alive; queued positions (kind 0) are plain Vec2s and never expire.
/// Lazily called from [`apply_ordered_unit_movement`] — the Rust
/// counterpart of the CommandAI update tick.
///
/// Check the copied queue without holding a guard. Prune only the
/// invalid targets from the live queue so unrelated appends survive.
pub(crate) fn prune_invalid_queued_targets(world: &DynamicWorld, sampled: &mut UnitOrder) {
    if sampled.queue.is_empty() {
        return;
    }
    let invalid: Vec<(u8, i32)> = sampled
        .queue
        .iter()
        .filter_map(|target| match target.kind {
            UnitOrderTarget::RETIRED_BUILDING => Some((target.kind, target.id)),
            1 => (!order_target_building_exists(world, target.id)).then_some((1, target.id)),
            2 => order_target_unit(world, target.id)
                .is_none_or(|u| !u.valid)
                .then_some((2, target.id)),
            _ => None,
        })
        .collect();
    if invalid.is_empty() {
        return;
    }
    let valid = |target: &UnitOrderTarget| !invalid.contains(&(target.kind, target.id));
    sampled.queue.retain(valid);
    if let Some(mut order) = world.unit_orders.get_mut(&sampled.unit_id) {
        order.queue.retain(valid);
    }
}

pub(crate) fn unit_has_stance(world: &DynamicWorld, unit_id: i32, stance: u8) -> bool {
    world
        .unit_orders
        .get(&unit_id)
        .is_some_and(|order| order.stances & (1_u32 << stance) != 0)
}

pub(crate) fn boost_should_land_near_target(world: &DynamicWorld, unit: &EnemyUnit) -> bool {
    let order = world.unit_orders.get(&unit.id).map(|o| {
        (
            o.target_kind,
            o.target_id,
            o.stances,
            o.target_x.zip(o.target_y),
        )
    });
    if let Some((kind, id, stances, point)) = order {
        let target = match kind {
            1 => ordered_opposing_building(world, unit, id).map(|(_, x, y)| (x, y)),
            2 => order_target_unit(world, id).and_then(|target| {
                (target.valid && target.team != unit.team).then_some((target.x, target.y))
            }),
            _ if stances & (1_u32 << 3) != 0 => point,
            _ => None,
        };
        if let Some((x, y)) = target {
            return (x - unit.x).hypot(y - unit.y) <= unit.attack_range;
        }
    }
    nearest_opposing_unit(world, unit.team, unit.x, unit.y)
        .is_some_and(|(_, x, y)| (x - unit.x).hypot(y - unit.y) <= unit.attack_range)
}

pub(crate) const BUILDER_RANGE: f32 = 220.0;

pub(crate) fn builder_unit_hit_size(unit_type: i16) -> Option<f32> {
    unit_build_speed(unit_type)?;
    Some(crate::game::content::unit_movement(unit_type).hit_size)
}

pub(crate) fn unit_build_speed(unit_type: i16) -> Option<f32> {
    let speed = crate::game::unit_types::unit_stats(unit_type)?.build_speed;
    (speed > 0.0).then_some(speed)
}

pub(crate) fn unit_build_range(unit_type: i16) -> f32 {
    crate::game::unit_types::unit_stats(unit_type).map_or(BUILDER_RANGE, |stats| stats.build_range)
}

pub(crate) fn unit_plan_world(position: i32) -> (f32, f32) {
    (
        (position >> 16) as i16 as f32 * 8.0,
        position as i16 as f32 * 8.0,
    )
}

pub(crate) fn unit_within_build_range(unit: &EnemyUnit, position: i32) -> bool {
    let (x, y) = unit_plan_world(position);
    (unit.x - x).hypot(unit.y - y) <= unit_build_range(unit.unit_type)
}

/// Remaining-tick work for one constructing unit. `PendingBuild.remaining_ticks`
/// is initialized as `buildTime / 0.5 / teamSpeed`, so a 0.5-speed unit
/// contributes `delta` per tick (Java `type.buildSpeed / buildCost`).
pub(crate) fn unit_construction_work(unit: &EnemyUnit, delta_ticks: f32) -> f32 {
    effective_unit_build_speed(unit).unwrap_or(0.0) / 0.5 * delta_ticks.max(0.0)
}

pub(crate) fn unit_has_place_plan(unit: &EnemyUnit, position: i32) -> bool {
    unit.build_plans
        .iter()
        .any(|plan| !plan.breaking && plan.position == position)
}

use crate::network::units::*;

use crate::network::combat::*;
use crate::network::economy::*;

#[cfg(test)]
mod clearance_tests {
    use super::segment_touches_tile;
    #[test]
    fn sliding_on_a_wall_does_not_obstruct_the_departing_ray() {
        let at = (21, 13);
        let r = 7.9;
        assert!(!segment_touches_tile(
            (175.9, 107.48539),
            (176., 56.),
            at,
            r
        ));
        assert!(!segment_touches_tile((175.9, 104.), (175.9, 56.), at, r));
        assert!(segment_touches_tile(
            (175.89, 107.48539),
            (176., 56.),
            at,
            r
        ));
        assert!(segment_touches_tile((175.9, 104.), (174., 56.), at, r));
    }
}
