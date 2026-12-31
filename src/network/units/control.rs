//! Unit movement physics, LogicAI movement, possession and control switch.
//! Units facade re-exports through crate::network::units::*.

use crate::network::wire::auth::player_team;
use crate::network::world::*;
use dashmap::DashMap;

use super::*;

pub(crate) fn unit_move_physics(unit_type: i16) -> (f32, f32, f32, bool, f32) {
    crate::game::unit_types::unit_stats(unit_type)
        .map(|stats| {
            (
                stats.speed,
                stats.accel,
                stats.drag,
                stats.omni_movement,
                stats.rotate_speed,
            )
        })
        .unwrap_or((1.0, 0.5, 0.3, true, 5.0))
}

pub(crate) fn unit_move_toward_angle(current: f32, target: f32, max_delta: f32) -> f32 {
    let mut delta = (target - current) % 360.0;
    if delta > 180.0 {
        delta -= 360.0;
    } else if delta < -180.0 {
        delta += 360.0;
    }
    if delta.abs() <= max_delta {
        target
    } else {
        current + delta.signum() * max_delta
    }
}

pub(crate) fn logic_move_at(
    unit: &mut EnemyUnit,
    target_vx: f32,
    target_vy: f32,
    delta_ticks: f32,
) {
    let (_, accel, _, _, _) = unit_move_physics(unit.unit_type);
    let target_len = (target_vx * target_vx + target_vy * target_vy).sqrt();
    let dvx = target_vx - unit.velocity_x;
    let dvy = target_vy - unit.velocity_y;
    let limit = accel * target_len * delta_ticks;
    let length_sq = dvx * dvx + dvy * dvy;
    let scale = if length_sq > limit * limit {
        (limit * limit / length_sq).sqrt()
    } else {
        1.0
    };
    unit.velocity_x += dvx * scale;
    unit.velocity_y += dvy * scale;
}

/// UnitComp.rotateMove (UnitComp.java:146-152) for `!omniMovement` types.
pub(crate) fn logic_rotate_move(
    unit: &mut EnemyUnit,
    desired_vx: f32,
    desired_vy: f32,
    delta_ticks: f32,
) {
    use crate::game::{arc_angle, arc_cos, arc_sin};
    let desired_len = (desired_vx * desired_vx + desired_vy * desired_vy).sqrt();
    if desired_len == 0. {
        return;
    }
    let rot_rad = unit.rotation.to_radians();
    logic_move_at(
        unit,
        arc_cos(rot_rad) * desired_len,
        arc_sin(rot_rad) * desired_len,
        delta_ticks,
    );
    super::steering::look(unit, arc_angle(desired_vx, desired_vy), delta_ticks);
}

/// VelComp.update() (VelComp.java:21-33): integrate existing velocity,
/// zero blocked axes, apply drag. Runs before LogicAI.updateMovement.
pub(crate) fn integrate_unit_velocity(unit: &mut EnemyUnit, unit_type: i16, delta_ticks: f32) {
    integrate_unit_velocity_drag(unit, unit_type, delta_ticks, 1.);
}

pub(crate) fn integrate_unit_velocity_drag(
    unit: &mut EnemyUnit,
    unit_type: i16,
    delta_ticks: f32,
    drag_multiplier: f32,
) {
    // Unobstructed flight, used by missiles and attack runs.
    let pos = (
        unit.x + unit.velocity_x * delta_ticks,
        unit.y + unit.velocity_y * delta_ticks,
    );
    finish_velocity(unit, unit_type, pos, delta_ticks, drag_multiplier);
}

pub(crate) fn integrate_world_velocity(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    unit: &mut EnemyUnit,
    delta_ticks: f32,
    drag_multiplier: f32,
) {
    let pos = super::collision::slide(
        world,
        unit,
        unit.velocity_x * delta_ticks,
        unit.velocity_y * delta_ticks,
    );
    finish_velocity(unit, unit.unit_type, pos, delta_ticks, drag_multiplier);
    if crate::game::unit_types::unit_stats(unit.unit_type).is_some_and(|s| s.bounded) {
        bound_chassis(world, unit, delta_ticks);
    }
    crate::network::combat::abilities::after_motion(world, out, unit);
    super::repel_from_spawns(world, unit, delta_ticks, false);
    super::terrain::sample_chassis(world, out, unit, delta_ticks);
    crate::network::buildings::conveyor::push(world, unit, delta_ticks);
    if unit.elevation < 0.09
        && crate::network::combat::boost_properties(unit.unit_type).is_some()
        && !crate::network::combat::collision_position_passable(world, unit, unit.x, unit.y)
    {
        unit.elevation = 1.;
    }
}

/// Remote players still run VelComp. Slide and drag affect the velocity
/// seen by weapons even though synchronization restores the reported pose.
pub(crate) fn bound_controlled(world: &DynamicWorld, session: &mut SessionPlayer, dt: f32) -> bool {
    let (limited, waves) = {
        let rules = world.wave_rules.read();
        (rules.limit_map_area, rules.waves_enabled)
    };
    if !limited
        && session.velocity_x == 0.
        && session.velocity_y == 0.
        && (!waves || world.enemy_spawns.read().is_empty())
    {
        return false;
    }
    let mut unit = match session.controlled_unit {
        ControlledUnit::Building(_) => return false,
        ControlledUnit::Core => crate::network::combat::avatar::body(world, session.unit_id),
        ControlledUnit::Standard(id) => world.enemies.get(&id).map(|u| u.clone()),
    };
    let Some(unit) = unit.as_mut().filter(|u| u.health > 0.) else {
        return false;
    };
    let kind = unit.unit_type;
    let before = (unit.x, unit.y);
    let velocity = (unit.velocity_x, unit.velocity_y);
    if velocity != (0., 0.) {
        let drag = crate::network::combat::terrain_drag(world, unit);
        let predicted =
            super::collision::slide(world, unit, unit.velocity_x * dt, unit.velocity_y * dt);
        finish_velocity(unit, kind, predicted, dt, drag);
        (unit.x, unit.y) = before;
    }
    if limited && crate::game::unit_types::unit_stats(kind).is_some_and(|s| s.bounded) {
        bound_chassis(world, unit, dt);
    }
    super::repel_from_spawns(world, unit, dt, true);
    if before == (unit.x, unit.y) && velocity == (unit.velocity_x, unit.velocity_y) {
        return false;
    }
    // A new network snapshot wins over this detached tick.
    if let Some(mut live) = world.player_sessions.get_mut(&session.unit_id).filter(|s| {
        s.controlled_unit == session.controlled_unit
            && s.last_snapshot == session.last_snapshot
            && (s.x, s.y, s.velocity_x, s.velocity_y)
                == (session.x, session.y, session.velocity_x, session.velocity_y)
    }) {
        (live.x, live.y) = (unit.x, unit.y);
        (live.velocity_x, live.velocity_y) = (unit.velocity_x, unit.velocity_y);
        *session = live.clone();
    } else {
        return false;
    }
    if let Some(id) = session.controlled_unit.standard_id() {
        if let Some(mut body) = world
            .enemies
            .get_mut(&id)
            .filter(|u| (u.x, u.y) == before && (u.velocity_x, u.velocity_y) == velocity)
        {
            (body.x, body.y) = (unit.x, unit.y);
            (body.velocity_x, body.velocity_y) = (unit.velocity_x, unit.velocity_y);
        }
    }
    if let Some(mut combat) = world
        .players
        .get_mut(&session.unit_id)
        .filter(|p| !p.dead && (p.x, p.y) == before)
    {
        (combat.x, combat.y) = (unit.x, unit.y);
    }
    true
}

/// Units may fly one tile past the border. Apply the inward push before
/// the controller chooses a new course and keep ground bodies on the map.
pub(crate) fn bound_chassis(world: &DynamicWorld, unit: &mut EnemyUnit, dt: f32) {
    let rules = world.wave_rules.read();
    let (left, bottom, width, height) = if rules.limit_map_area && !rules.is_ai_team(unit.team) {
        (
            rules.limit_x,
            rules.limit_y,
            rules.limit_width,
            rules.limit_height,
        )
    } else {
        (0, 0, world.width, world.height)
    };
    drop(rules);
    let grounded = super::unit_is_grounded(unit.elevation);
    let push = |position: &mut f32, velocity: &mut f32, start: i32, extent: i32| {
        let min = start.wrapping_mul(8) as f32;
        let max = min + extent.wrapping_mul(8) as f32 - 8.;
        // Zero and negative extents are valid mlog inputs. Both edges can
        // push in the same tick. Arc clamps to the lower edge if inverted.
        let correction = (min - *position).max(0.) - (*position - max).max(0.);
        let cap = 10. / dt.max(1.);
        *velocity += (correction / 8. * dt).clamp(-cap, cap);
        let margin = if grounded { 0. } else { 8. };
        *position = position.min(max + margin).max(min - margin);
    };
    push(&mut unit.x, &mut unit.velocity_x, left, width);
    push(&mut unit.y, &mut unit.velocity_y, bottom, height);
}

fn finish_velocity(
    unit: &mut EnemyUnit,
    unit_type: i16,
    pos: (f32, f32),
    delta_ticks: f32,
    drag_multiplier: f32,
) {
    let (_, _, drag, _, _) = unit_move_physics(unit_type);
    let (px, py) = (unit.x, unit.y);
    (unit.x, unit.y) = pos;
    if (unit.x - px).abs() <= 0.000001 {
        unit.velocity_x = 0.0;
    }
    if (unit.y - py).abs() <= 0.000001 {
        unit.velocity_y = 0.0;
    }
    let drag = drag * drag_multiplier.max(0.0);
    let scale = (1.0 - drag * delta_ticks).max(0.0);
    unit.velocity_x *= scale;
    unit.velocity_y *= scale;
}

/// LogicAI `case move` → `moveTo(dest, 1f, 30f)` + UnitComp.moveAt.
pub(crate) fn logic_accelerate_toward(
    world: &DynamicWorld,
    unit: &mut EnemyUnit,
    target_x: f32,
    target_y: f32,
    delta_ticks: f32,
) {
    logic_move_to(world, unit, target_x, target_y, 1.0, 30.0, delta_ticks);
}

/// Arc `UnitAI.moveTo(target, circleLength, smooth)`: accelerate toward the
/// target until inside `circle_length`, scaling speed over the `smooth`
/// approach band. `move` uses (1, 30); `approach` uses (moveRad - 7, 7).
fn logic_move_to(
    world: &DynamicWorld,
    unit: &mut EnemyUnit,
    target_x: f32,
    target_y: f32,
    circle_length: f32,
    smooth: f32,
    delta_ticks: f32,
) {
    super::steering::approach(
        world,
        unit,
        (target_x, target_y),
        circle_length,
        smooth,
        unit.elevation >= 0.09 || circle_length != 1.,
        delta_ticks,
    );
}

/// `Unit.closestEnemyCore()` (desktop 159.7 LogicAI autoPathfind): nearest
/// live core of any other team, by tile-origin position (the same
/// convention ulocate uses).
fn enemy_cores(world: &DynamicWorld, team: u8) -> Vec<(i32, i16)> {
    let teams = registered_core_teams(world);
    if teams.is_empty() {
        return world
            .tiles
            .iter()
            .filter(|t| {
                t.team != team
                    && t.team != 0
                    && t.health > 0.
                    && crate::network::buildings::snapshot::is_core_block(t.block)
            })
            .map(|t| (t.position, t.block))
            .collect();
    }
    teams
        .into_iter()
        .filter(|&id| id != team && id != 0)
        .flat_map(|id| team_core_snapshot(world, id))
        .filter(|c| c.health > 0.)
        .map(|c| (c.position, c.block))
        .collect()
}

/// Timing fixtures for the isolated VelComp + LogicAI.updateMovement pass.
#[cfg(test)]
pub(crate) fn apply_logic_unit_movement(
    world: &DynamicWorld,
    snapshot: &EnemyUnit,
    delta_ticks: f32,
) -> bool {
    update_logic_controller(
        world,
        &crate::network::outbound::NOOP,
        snapshot,
        delta_ticks,
        None,
        &mut terrain::LandingPass::default(),
    )
}

/// AIController.updateVisuals applies a small translation between velocity
/// integration and steering. Its phase depends on the world's simulation clock.
pub(crate) fn update_flight_wobble(unit: &mut EnemyUnit, time: f32, delta: f32) {
    if unit.elevation >= 0.09
        && crate::game::unit_types::unit_stats(unit.unit_type).is_some_and(|s| s.wobble)
    {
        let phase = (time + ((unit.id % 10) * 12) as f32) / 25.0;
        unit.x += crate::game::arc_sin(phase) * 0.05 * delta * unit.elevation;
        unit.y += crate::game::arc_cos(phase) * 0.05 * delta * unit.elevation;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LogicTurn {
    Skipped,
    Updated,
    LastAim,
}

#[cfg(test)]
pub(crate) fn update_logic_controller(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    snapshot: &EnemyUnit,
    delta_ticks: f32,
    time: Option<f32>,
    landings: &mut terrain::LandingPass,
) -> bool {
    logic_turn(world, out, snapshot, delta_ticks, time, landings, false) == LogicTurn::Updated
}

pub(crate) fn logic_turn(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    snapshot: &EnemyUnit,
    delta_ticks: f32,
    time: Option<f32>,
    landings: &mut terrain::LandingPass,
    advance_lease: bool,
) -> LogicTurn {
    if !unit_bound_to_logic(world, snapshot.id) {
        return LogicTurn::Skipped;
    }
    let order = world
        .unit_orders
        .get(&snapshot.id)
        .map(|order| order.clone())
        .unwrap_or_else(|| fresh_command_order(snapshot.id, 0));
    let drag = crate::network::combat::terrain_drag(world, snapshot);
    let mut unit = snapshot.clone();
    integrate_world_velocity(world, out, &mut unit, delta_ticks, drag);
    use crate::network::{buildings::construction::work, simulation::units::builder};
    let (mining, shoot, boost, mut credit) = world
        .game_state
        .extras
        .logic_controls
        .get(&unit.id)
        .map(|c| {
            (
                c.mine_tile,
                c.aim.is_some_and(|a| a.shoot),
                c.boost,
                c.build_credit,
            )
        })
        .unwrap_or_default();
    let unlimited = work::unrestricted(world);
    builder::contribute(world, out, &mut unit, &mut credit, delta_ticks, unlimited);
    if let Some(mut controller) = world.game_state.extras.logic_controls.get_mut(&unit.id) {
        controller.build_credit = credit;
    }
    if let Some(now) = time.filter(|_| unit.elevation >= 0.09) {
        update_flight_wobble(&mut unit, now, delta_ticks);
        builder::preferred(&mut unit, unlimited, mining, delta_ticks);
    }
    let expired = advance_lease
        && crate::network::simulation::logic::lease_expired(
            world,
            unit.id,
            &mut unit.authority,
            delta_ticks,
        );
    if !expired {
        steer_logic(
            world,
            &mut unit,
            &order,
            delta_ticks,
            unlimited,
            mining,
            shoot,
        );
        if matches!(unit.authority, UnitAuthority::Logic { .. }) {
            unit.elevation = landings.next_elevation(world, &unit, boost, delta_ticks);
        }
    }
    let Some(mut live) = world
        .enemies
        .get_mut(&unit.id)
        .filter(|u| u.x == snapshot.x && u.y == snapshot.y && u.authority == snapshot.authority)
    else {
        return LogicTurn::Skipped;
    };
    live.authority = unit.authority;
    (live.x, live.y) = (unit.x, unit.y);
    (live.velocity_x, live.velocity_y) = (unit.velocity_x, unit.velocity_y);
    live.rotation = unit.rotation;
    live.elevation = unit.elevation;
    if live.build_plans == snapshot.build_plans {
        live.build_plans = unit.build_plans;
    }
    if expired {
        LogicTurn::LastAim
    } else {
        LogicTurn::Updated
    }
}

/// A native load can restore a LogicAI, or a processor can take over a
/// valid descending aircraft. Position, drag and builder work have
/// already run in its group slot. Descending bodies own a separate clock.
pub(crate) fn descending_logic(
    world: &DynamicWorld,
    out: &dyn crate::network::outbound::FrameEmit,
    unit: &mut EnemyUnit,
    dt: f32,
) {
    use crate::network::simulation::{logic, units::builder};
    let unlimited = crate::network::buildings::construction::work::unrestricted(world);
    let (mining, shoot) = world
        .game_state
        .extras
        .logic_controls
        .get(&unit.id)
        .map(|c| (c.mine_tile, c.aim.is_some_and(|a| a.shoot)))
        .unwrap_or_default();
    if unit.elevation >= 0.09 {
        update_flight_wobble(unit, *world.game_state.simulation_time.read(), dt);
        builder::preferred(unit, unlimited, mining, dt);
    }
    if logic::lease_expired(world, unit.id, &mut unit.authority, dt) {
        logic::finish_aim(world, out, unit, dt, LogicTurn::LastAim);
        clear_replaced_controller(world, unit.id);
        super::orders::reset_logic_clock(world, unit);
        let default = default_unit_authority(world, unit);
        super::orders::reset_released_body(unit, default, mining);
        return;
    }
    let order = world
        .unit_orders
        .get(&unit.id)
        .map(|o| o.clone())
        .unwrap_or_else(|| fresh_command_order(unit.id, 0));
    steer_logic(world, unit, &order, dt, unlimited, mining, shoot);
    if let Some(angle) = logic::finish_aim(world, out, unit, dt, LogicTurn::Updated) {
        // This controller owns the detached hull until it lands or heals.
        unit.rotation = angle;
    }
}

fn steer_logic(
    world: &DynamicWorld,
    unit: &mut EnemyUnit,
    order: &UnitOrder,
    delta_ticks: f32,
    unlimited: bool,
    mining: Option<i32>,
    shoot: bool,
) {
    use crate::network::simulation::units::builder;
    let goal = order.target_x.zip(order.target_y);
    match order.logic_control {
        logic_control::MOVE | logic_control::PATHFIND => {
            if let Some(point) = goal {
                if order.logic_control == logic_control::PATHFIND && unit.elevation < 0.09 {
                    let step = unit_orders::flow::request(world, unit, point, point);
                    if step.should_move {
                        let near = (step.dest_x - point.0).abs() <= 4.1
                            && (step.dest_y - point.1).abs() <= 4.1;
                        logic_move_to(
                            world,
                            unit,
                            step.dest_x,
                            step.dest_y,
                            1.,
                            if near { 30. } else { 0. },
                            delta_ticks,
                        );
                    }
                } else {
                    logic_accelerate_toward(world, unit, point.0, point.1, delta_ticks);
                }
            }
        }
        logic_control::APPROACH => {
            if let Some(point) = goal {
                let radius = f32::from_bits(order.target_id as u32);
                steering::approach(world, unit, point, radius - 7., 7., true, delta_ticks);
            }
        }
        logic_control::AUTO_PATHFIND => auto_path(world, unit, delta_ticks),
        logic_control::STOP => unit.build_plans.clear(),
        _ => {}
    }
    if !shoot
        || crate::game::unit_types::unit_stats(unit.unit_type).is_some_and(|s| !s.omni_movement)
    {
        builder::preferred(unit, unlimited, mining, delta_ticks);
    }
}

fn auto_path(world: &DynamicWorld, unit: &mut EnemyUnit, dt: f32) {
    let origin = (unit.x, unit.y);
    let distance2 =
        |(x, y): (f32, f32)| (x - origin.0) * (x - origin.0) + (y - origin.1) * (y - origin.1);
    use crate::network::{
        buildings::construction::building_world_center,
        combat::enemy::{enemy_goals_field, navigation_index, world_to_tile, NavigationClass},
    };
    let cores = enemy_cores(world, unit.team);
    let core = cores
        .iter()
        .map(|&(pos, block)| building_world_center(pos, block))
        .min_by(|&a, &b| distance2(a).total_cmp(&distance2(b)));
    let stop = crate::game::unit_types::unit_stats(unit.unit_type)
        .map_or(unit.attack_range, |s| s.max_range)
        * 0.5;
    if core.is_some_and(|p| distance2(p) < stop * stop) {
        return;
    }
    let rules = world.wave_rules.read();
    let use_spawns = rules.waves_enabled && unit.team == rules.default_team;
    let radius = rules.drop_zone_radius + 120.;
    drop(rules);
    let spawns = if use_spawns {
        world.enemy_spawns.read().clone()
    } else {
        vec![]
    };
    let nearest = spawns
        .iter()
        .map(|&(x, y)| (f32::from(x) * 8., f32::from(y) * 8.))
        .min_by(|&a, &b| distance2(a).total_cmp(&distance2(b)));
    if nearest.is_some_and(|p| distance2(p) < radius * radius) {
        return;
    }
    if unit.elevation >= 0.09 {
        if let Some(point) = core.or(nearest) {
            steering::approach(world, unit, point, stop, 100., true, dt);
        }
    } else {
        let Some(start) = navigation_index(world, world_to_tile(unit.x), world_to_tile(unit.y))
        else {
            return;
        };
        let goals: Vec<_> = cores
            .into_iter()
            .map(|(p, _)| (p >> 16, p as i16 as i32))
            .chain(
                spawns
                    .into_iter()
                    .map(|(x, y)| (i32::from(x), i32::from(y))),
            )
            .filter_map(|(x, y)| navigation_index(world, x, y))
            .collect();
        if goals.is_empty() {
            return;
        }
        let costs = enemy_goals_field(
            world,
            NavigationClass::for_unit(unit.unit_type),
            unit.team,
            goals,
        );
        let Some(n) = mining::choose_flow_step(&costs, world.width, world.height, start, |_| true)
        else {
            return;
        };
        let next = (
            (n as i32 % world.width) as f32 * 8.,
            (n as i32 / world.width) as f32 * 8.,
        );
        if crate::network::combat::collision_position_passable(world, unit, next.0, next.1) {
            let angle = crate::game::arc_angle(next.0 - unit.x, next.1 - unit.y).to_radians();
            let speed = crate::network::combat::terrain_speed(world, unit);
            steering::apply(
                world,
                unit,
                (
                    crate::game::arc_cos(angle) * speed,
                    crate::game::arc_sin(angle) * speed,
                ),
                dt,
            );
        }
    }
}

/// Snapshot fields comparable to ParLogicMoveTiming158.
pub(crate) type LogicMovementSnapshot = (
    f32,
    f32,
    f32,
    f32,
    &'static str,
    Option<f32>,
    Option<f32>,
    bool,
    bool,
);

pub(crate) fn logic_movement_snapshot(
    world: &DynamicWorld,
    unit_id: i32,
) -> Option<LogicMovementSnapshot> {
    let unit = world.enemies.get(&unit_id)?;
    let order = world.unit_orders.get(&unit_id);
    let is_logic = matches!(unit.authority, UnitAuthority::Logic { .. });
    let (control, move_x, move_y) = if is_logic {
        let control = match order.as_ref().map(|o| o.logic_control).unwrap_or(0) {
            crate::network::world::logic_control::STOP => "stop",
            crate::network::world::logic_control::MOVE => "move",
            _ => "idle",
        };
        let (mx, my) = match order.as_ref().map(|o| o.logic_control).unwrap_or(0) {
            crate::network::world::logic_control::MOVE => {
                let o = order.as_ref().unwrap();
                (o.target_x, o.target_y)
            }
            crate::network::world::logic_control::STOP => (Some(0.0), Some(0.0)),
            _ => (Some(0.0), Some(0.0)),
        };
        (control, mx, my)
    } else {
        ("none", None, None)
    };
    let processor_valid = match unit.authority {
        UnitAuthority::Logic {
            processor_pos,
            processor_generation,
            ..
        } => processor_lease_valid(world, processor_pos, processor_generation),
        _ => false,
    };
    Some((
        unit.x,
        unit.y,
        unit.velocity_x,
        unit.velocity_y,
        control,
        move_x,
        move_y,
        is_logic,
        processor_valid,
    ))
}

/// Release only the pilot's reservation when a session ends. The
/// restored controller decides whether a physical plan can continue.
pub(crate) fn release_player_control(world: &DynamicWorld, player: &mut SessionPlayer) {
    crate::network::buildings::plans::pause_player_build_queue(world, player);
    if matches!(player.controlled_unit, ControlledUnit::Standard(_)) {
        switch_player_unit(world, player, None);
    }
}

/// Performs the complete `PlayerComp.unit(newUnit)` transition as one
/// authoritative operation. The unusual 158.1 ordering is observable:
/// the incoming CommandAI's command is saved first, then that value is used
/// while restoring the old unit, and only then is the incoming controller
/// replaced by Player. Splitting A→B into release(A) + acquire(B) reverses
/// those first two steps and restores the wrong command to A.
///
/// `new_unit = None` mirrors `clearUnit()`. Queue, active target and stances
/// belong to the discarded CommandAI object and are never restored.
pub(crate) fn switch_player_unit(
    world: &DynamicWorld,
    player: &mut SessionPlayer,
    new_unit: Option<i32>,
) {
    let incoming = new_unit.and_then(|id| world.enemies.get(&id).map(|unit| unit.clone()));
    if new_unit.is_some() && incoming.is_none() {
        return;
    }
    switch_player_unit_with_snapshot(world, player, incoming);
}

/// Commit a controller switch using the pre-claim snapshot. It preserves the
/// previous command and inventory even when the RPC has reserved the target.
pub(crate) fn switch_player_unit_with_snapshot(
    world: &DynamicWorld,
    player: &mut SessionPlayer,
    incoming: Option<EnemyUnit>,
) {
    let new_unit = incoming.as_ref().map(|unit| unit.id);
    let old_unit = player.controlled_unit.standard_id();
    let leaving_building =
        new_unit.is_none() && matches!(player.controlled_unit, ControlledUnit::Building(_));
    if old_unit == new_unit && !leaving_building {
        return;
    }

    if world.strategy.player_plans.contains_key(&player.unit_id) {
        crate::network::buildings::plans::pause_player_build_queue(world, player);
        player.active_plans.clear();
    }
    let incoming_was_command_ai = incoming
        .as_ref()
        .is_some_and(|unit| unit.authority == UnitAuthority::Command);
    if let Some(incoming) = incoming.as_ref().filter(|_| incoming_was_command_ai) {
        player.last_command = Some(
            world
                .unit_orders
                .get(&incoming.id)
                .map(|order| order.command)
                .unwrap_or_else(|| {
                    crate::network::economy::default_unit_command(incoming.unit_type)
                }),
        );
    }

    // Steps 2-3: reset A to a fresh default controller, then apply the
    // player slot saved from B. CommandAI.command rejects unsupported
    // commands, so the fresh controller keeps its type default in that case.
    if let Some(old_id) = old_unit {
        let old = world.enemies.get(&old_id).map(|unit| unit.clone());
        if let Some(old) = old {
            let default = default_unit_authority(world, &old);
            if let Some(mut live) = world.enemies.get_mut(&old_id) {
                live.authority = default;
            }
            if default == UnitAuthority::Command {
                let mut command = crate::network::economy::default_unit_command(old.unit_type);
                if let Some(saved) = player.last_command.filter(|saved| {
                    crate::network::decoders::unit_allows_command(old.unit_type, *saved)
                }) {
                    // Reissuing a supported command clears a physical
                    // plan. Resetting to BuilderAI alone leaves it intact.
                    crate::network::units::clear_builder_plans(world, old_id);
                    command = saved;
                }
                world
                    .unit_orders
                    .insert(old_id, fresh_command_order(old_id, command));
            } else {
                world.unit_orders.remove(&old_id);
                // CommandAI clears the beam on a new command. A core ship
                // handing back to BuilderAI retains its physical mineTile.
                if let Some(beam) = player.mining_position.filter(|_| {
                    crate::game::unit_types::unit_stats(old.unit_type)
                        .is_some_and(|s| s.wave_ai == crate::game::unit_types::WaveAI::Builder)
                }) {
                    use crate::state::game_state::{BuilderMode, BuilderState, Prebuild};
                    let mut worker = world.game_state.extras.builders.entry(old_id).or_default();
                    *worker = BuilderState {
                        mode: BuilderMode::Core,
                        credit: worker.credit,
                        prebuild: Prebuild {
                            beam: Some(beam),
                            ..Default::default()
                        },
                        ..Default::default()
                    };
                }
            }
        }
    }

    // Step 4: Player.unit now points at B (or null).
    player.controlled_unit = new_unit.map_or(ControlledUnit::Core, ControlledUnit::Standard);
    (player.carried_item, player.carried_amount) = incoming
        .as_ref()
        .map(crate::network::units::unit_fields::stack_record)
        .unwrap_or((-1, 0));
    player.mining_position = incoming
        .as_ref()
        .and_then(|u| super::mining::active_mine_tile(world, u, None));
    player.mining_progress = incoming.as_ref().map_or(0., |u| u.mine_progress);

    let Some(incoming) = incoming else {
        return;
    };

    // Drop the old controller's command queue and processor lease without
    // making the unit temporarily available to a second player.
    super::orders::clear_replaced_controller(world, incoming.id);
    let team = player_team(world, player);
    if let Some(mut live) = world.enemies.get_mut(&incoming.id) {
        // Clearing a controller lease cannot erase physical mining work.
        live.mine_progress = incoming.mine_progress;
        live.team = team;
        live.authority = UnitAuthority::Player {
            player_id: player.id,
        };
    }
}

/// Marks the unit as held by RTS orders (`CommandAI` with an active
/// target). Possession wins: a possessed unit keeps Player authority even
/// though a command packet may still overwrite its order, mirroring Java's
/// `commandUnits` acting only on `CommandAI` controllers.
pub(crate) fn acquire_command_control(world: &DynamicWorld, unit_id: i32) {
    if let Some(mut unit) = world.enemies.get_mut(&unit_id) {
        if !matches!(unit.authority, UnitAuthority::Player { .. }) {
            unit.authority = UnitAuthority::Command;
        }
    }
}

/// Drops Command authority once no active RTS target remains (exhausted
/// queue, SetUnitCommand target reset, stop stance). Player and Logic
/// authority are never clobbered by order churn.
pub(crate) fn release_command_control(world: &DynamicWorld, unit_id: i32) {
    // dashmap-guard: allow DM900 reason="default_unit_authority reads wave rules and game state only; it does not access world.enemies"
    let default = world
        .enemies
        .get(&unit_id)
        .filter(|unit| unit.authority == UnitAuthority::Command)
        .map(|unit| default_unit_authority(world, &unit));
    if let (Some(mut unit), Some(default)) = (world.enemies.get_mut(&unit_id), default) {
        unit.authority = default;
    }
}

/// Possession resolved from BOTH sources: the live session table (which
/// carries the authoritative player id for the wire) and the unit's Player
/// authority (which survives transient session races). The unit counts as
/// possessed when either source says so.
pub(crate) fn unit_possessed_by(world: &DynamicWorld, unit_id: i32) -> Option<i32> {
    crate::network::units::controller::controlling_player_for_unit(world, unit_id).or_else(|| {
        world
            .enemies
            .get(&unit_id)
            .and_then(|unit| match unit.authority {
                UnitAuthority::Player { player_id } => Some(player_id),
                _ => None,
            })
    })
}

/// Drops every control association of a unit that is leaving the world
/// (death, kamikaze, payload pickup/entry): its order is removed and a
/// possessing session waits for a replacement core avatar. The authority field
/// lives on the unit, so it disappears with the `enemies` entry itself.
pub(crate) fn detach_unit_control(world: &DynamicWorld, unit_id: i32) {
    world.game_state.extras.payload_transfers.remove(&unit_id);
    world.game_state.extras.formation_slots.remove(&unit_id);
    world.game_state.extras.entry_targets.remove(&unit_id);
    world.game_state.extras.path_requests.remove(&unit_id);
    world.unit_orders.remove(&unit_id);
    super::respawn::detach(world, ControlledUnit::Standard(unit_id));
}
