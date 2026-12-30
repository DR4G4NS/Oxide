//! Builders perform work on their previous plan before looking
//! for a leader, returning to safety or choosing the next team blueprint.
pub(crate) mod leaders;
pub(crate) mod prebuild;
use super::*;
use crate::{
    engine::typeio::TeamBlockPlan,
    game::{arc_angle, content::unit_movement, unit_types::unit_stats, within},
    network::{
        buildings::construction::{self, building_world_center, work},
        combat::aim::command::support::{due, retreat, threatened_site, Defense},
        outbound::FrameEmit,
        units::{steering, unit_orders::waypoint},
        world::UnitBuildPlan,
    },
    state::game_state::{BuilderLead, BuilderMode, BuilderState},
};

fn at_goal(u: &EnemyUnit, p: &UnitBuildPlan, range: f32) -> bool {
    let (x, y) = building_world_center(p.position, p.block);
    within(u.x, u.y, x, y, range)
}

/// Movement follows the center of the tile's *current* block. This
/// point changes when an even-sized construction placeholder appears.
fn live_center(world: &DynamicWorld, pos: i32) -> (f32, f32) {
    building_world_center(pos, effective_block(world, pos))
}

/// Visual rotation and the hold-position check follow the planned block.
pub(crate) fn actively_building(world: &DynamicWorld, u: &EnemyUnit) -> bool {
    u.update_building
        && u.build_plans.first().is_some_and(|p| {
            work::unrestricted(world) || at_goal(u, p, unit_build_range(u.unit_type))
        })
}

pub(crate) fn preferred(u: &mut EnemyUnit, unlimited: bool, beam: Option<i32>, dt: f32) {
    let Some(s) = unit_stats(u.unit_type) else {
        return;
    };
    let active = u.build_plans.first().filter(|p| {
        s.rotate_to_building && u.update_building && (unlimited || at_goal(u, p, s.build_range))
    });
    let beam = beam.or_else(|| u.restored_activity.as_ref().and_then(|a| a.mine));
    let angle = if let Some(plan) = active {
        let (x, y) = building_world_center(plan.position, plan.block);
        arc_angle(x - u.x, y - u.y)
    } else if let Some(p) = beam {
        let (x, y) = unit_plan_world(p);
        arc_angle(x - u.x, y - u.y)
    } else if s.omni_movement && u.velocity_x * u.velocity_x + u.velocity_y * u.velocity_y >= 0.01 {
        arc_angle(u.velocity_x, u.velocity_y)
    } else {
        u.rotation
    };
    steering::look(u, angle, dt);
}

pub(crate) fn contribute(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    u: &mut EnemyUnit,
    credit: &mut f32,
    dt: f32,
    unlimited: bool,
) -> bool {
    let Some(speed) = effective_unit_build_speed(u).filter(|s| *s > 0.) else {
        return false;
    };
    // The queue can finish the same ledger a player just updated.
    // Never carry this lock into controller selection or unit movement.
    let _work = (!u.build_plans.is_empty()).then(|| world.persistence_lock.lock());
    u.build_plans.retain(|p| {
        // effective_block exposes the intended result while the player
        // owns the construction. The builder can still work on that ghost.
        if let Some(site) = world.pending_builds.get(&p.position) {
            return site.team == u.team && (p.breaking || site.block == p.block);
        }
        construction::replacement::pending(world, u.team, p)
    });
    if !u.update_building {
        return false;
    }
    *credit = (*credit + dt).clamp(0., 10.);
    let mut changed = false;
    while *credit >= 1. && !u.build_plans.is_empty() {
        *credit -= 1.;
        let p = &u.build_plans[0];
        let (x, y) = live_center(world, p.position);
        if !(unlimited || within(u.x, u.y, x, y, unit_build_range(u.unit_type))) {
            continue;
        }
        match work::advance(world, out, u, p, speed) {
            work::Progress::Instant => {
                u.build_plans.remove(0);
                changed = true;
            }
            work::Progress::Invalid => {
                u.build_plans.remove(0);
            }
            work::Progress::Blocked => (),
            work::Progress::Building => changed = true,
            work::Progress::Finished(site) => {
                changed |= finish_ai_reconstruction(world, out, u.id, site);
            }
        }
    }
    changed
}

fn from_blueprint(b: &TeamBlockPlan) -> UnitBuildPlan {
    UnitBuildPlan {
        breaking: false,
        position: (i32::from(b.x) << 16) | i32::from(b.y as u16),
        block: b.block,
        rotation: b.rotation as u8,
        config: b.config.clone(),
    }
}

/// Existing saves can retain the destroyed tile without a separate team
/// queue. Recover those entries in stable order once, before selection.
fn queue(world: &DynamicWorld, team: u8) -> Vec<TeamBlockPlan> {
    let plans = world
        .team_build_plans
        .read()
        .teams
        .iter()
        .find(|entry| entry.team == i32::from(team))
        .map(|entry| entry.plans.clone())
        .unwrap_or_default();
    if !plans.is_empty() {
        return plans;
    }
    // Old saves can lack the plan section entirely. A live destruction
    // always inserts a plan, so an empty queue only needs this scan once.
    {
        let mut bases = world.strategy.bases.lock();
        if std::mem::replace(&mut bases.entry(team).or_default().recovered_plans, true) {
            return Vec::new();
        }
    }
    let mut recovered: Vec<_> = world
        .tiles
        .iter()
        .filter(|t| t.team == team)
        .filter_map(|t| {
            let (block, rotation, _, config) = ai_rebuild_plan(&t)?;
            crate::game::content::block_stats(block)
                .rebuildable
                .then_some(TeamBlockPlan {
                    x: (t.position >> 16) as i16,
                    y: t.position as i16,
                    block,
                    rotation: i16::from(rotation),
                    config,
                })
        })
        .collect();
    recovered.sort_by_key(|b| (b.x, b.y));
    for b in recovered.iter().rev() {
        construction::add_team_plan(world, team, b.clone());
    }
    recovered
}

fn cancelled(world: &DynamicWorld, u: &EnemyUnit, state: &BuilderState, p: &UnitBuildPlan) -> bool {
    if state.blueprint != Some(p.position) {
        return false;
    }
    let plans = world.team_build_plans.read();
    !plans
        .teams
        .iter()
        .filter(|g| g.team == i32::from(u.team))
        .any(|g| {
            g.plans.iter().any(|b| {
                b.x == (p.position >> 16) as i16 && b.y == p.position as i16 && b.block == p.block
            })
        })
}

fn acquire(
    world: &DynamicWorld,
    u: &mut EnemyUnit,
    state: &mut BuilderState,
    hold: bool,
    unlimited: bool,
    now: f32,
) {
    let interval = if world.wave_rules.read().team_rule(u.team).build_ai {
        10.
    } else {
        120.
    };
    if now >= state.build_scan && now - state.build_scan < interval {
        return;
    }
    let plans = queue(world, u.team);
    if plans.is_empty() {
        return;
    }
    state.build_scan = now;
    for plan in plans {
        let p = from_blueprint(&plan);
        if world.pending_builds.contains_key(&p.position) {
            continue;
        }
        if hold && !unlimited && !unit_within_build_range(u, p.position) {
            continue;
        }
        if effective_block(world, p.position) == p.block {
            if hold {
                continue;
            }
            construction::remove_team_plan(world, u.team, plan.x, plan.y);
            return;
        }
        if work::valid(world, u.team, &p)
            && (state.mode != BuilderMode::Core
                || hold
                || !threatened_site(world, u, unit_plan_world(p.position)))
        {
            state.blueprint = Some(p.position);
            u.build_plans.push(p);
        } else if hold {
            continue;
        }
        let mut queue = world.team_build_plans.write();
        if let Some(entry) = queue.teams.iter_mut().find(|t| t.team == i32::from(u.team)) {
            if let Some(i) = entry.plans.iter().position(|b| *b == plan) {
                let chosen = entry.plans.remove(i);
                entry.plans.push(chosen);
            }
        }
        return;
    }
}

fn prebuilding(world: &DynamicWorld, u: &EnemyUnit) -> bool {
    let rules = world.wave_rules.read();
    rules.team_rule(u.team).prebuild_ai && rules.is_ai_team(u.team)
}

/// Core ships without an explicit controller can build for their own team.
/// Wave teams without an RTS commander use the normal flight controller.
pub(crate) fn autonomous(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    u: &EnemyUnit,
    dt: f32,
) -> bool {
    if !unit_stats(u.unit_type)
        .is_some_and(|s| s.wave_ai == crate::game::unit_types::WaveAI::Builder)
    {
        return false;
    }
    if prebuilding(world, u) {
        drive(world, out, u, BuilderMode::Prebuild, dt);
        return true;
    }
    if crate::network::units::controller::builder_uses_wave_ai(world, u.team) {
        return false;
    }
    drive(world, out, u, BuilderMode::Core, dt);
    true
}

/// On a new builder command the secondary interval controls when
/// the unit first searches for someone to help. The body's existing work
/// credit survives the new CommandAI delegate.
pub(crate) fn delegate(world: &DynamicWorld, unit: &EnemyUnit, command: u8, assist_scan: f32) {
    let mode = command_mode(world, unit, command);
    if mode != BuilderMode::Prebuild {
        initialize(world, unit.id, mode, assist_scan);
    }
}

pub(crate) fn initialize(world: &DynamicWorld, id: i32, mode: BuilderMode, assist_scan: f32) {
    let mut state = world.game_state.extras.builders.entry(id).or_default();
    *state = BuilderState {
        mode,
        assist_scan,
        credit: state.credit,
        ..Default::default()
    };
}

pub(crate) fn descending_command(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    unit: &mut EnemyUnit,
    command: u8,
    dt: f32,
) {
    let mode = command_mode(world, unit, command);
    step(world, out, unit, mode, dt, true);
}

fn command_mode(world: &DynamicWorld, snapshot: &EnemyUnit, command: u8) -> BuilderMode {
    if prebuilding(world, snapshot) {
        BuilderMode::Prebuild
    } else if command == 3 {
        BuilderMode::Assist
    } else {
        BuilderMode::Rebuild
    }
}

pub(crate) fn update(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    snapshot: &EnemyUnit,
    command: u8,
    dt: f32,
) -> bool {
    let mode = command_mode(world, snapshot, command);
    drive(world, out, snapshot, mode, dt)
}

fn drive(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    snapshot: &EnemyUnit,
    mode: BuilderMode,
    dt: f32,
) -> bool {
    step(world, out, &mut snapshot.clone(), mode, dt, false)
}

/// A worker accumulates up to ten ticks of credit while idle, travelling
/// or carrying out another command. This also covers a plan retained by
/// an MSAV read before the AI chooses a new task.
pub(crate) fn passive_work(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    u: &mut EnemyUnit,
    dt: f32,
) -> bool {
    if !effective_unit_build_speed(u).is_some_and(|speed| speed > 0.) {
        return false;
    }
    if u.build_plans.is_empty() {
        if !u.update_building {
            return false;
        }
        let mut state = world.game_state.extras.builders.entry(u.id).or_default();
        state.credit = (state.credit + dt).clamp(0., 10.);
        return false;
    }
    let built = body_work(world, out, u, dt);
    if let Some(mut live) = world.enemies.get_mut(&u.id) {
        live.build_plans.clone_from(&u.build_plans);
    }
    built
}

/// A worker can contribute without a builder controller. During
/// descent this includes the final tick before impact.
pub(crate) fn body_work(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    u: &mut EnemyUnit,
    dt: f32,
) -> bool {
    let controls = &world.game_state.extras.builders;
    // A processor can take control of a restored aircraft during
    // descent. Its body still works before the controller's own turn.
    let mut credit = controls.get(&u.id).map(|s| s.credit).unwrap_or_else(|| {
        if matches!(u.authority, UnitAuthority::Logic { .. }) {
            world
                .game_state
                .extras
                .logic_controls
                .get(&u.id)
                .map_or(0., |c| c.build_credit)
        } else {
            0.
        }
    });
    let built = contribute(world, out, u, &mut credit, dt, work::unrestricted(world));
    controls
        .entry(u.id)
        .or_insert_with(|| BuilderState {
            mode: BuilderMode::Core,
            ..Default::default()
        })
        .credit = credit;
    built
}

pub(crate) fn descending(world: &DynamicWorld, out: &dyn FrameEmit, u: &mut EnemyUnit, dt: f32) {
    let mode = if prebuilding(world, u) {
        BuilderMode::Prebuild
    } else {
        BuilderMode::Core
    };
    step(world, out, u, mode, dt, true);
}

/// Live builders move before contributing to a plan. A native descent
/// reaches the same controller after its own movement and drag update.
fn step(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    u: &mut EnemyUnit,
    mode: BuilderMode,
    dt: f32,
    descending: bool,
) -> bool {
    let core = mode == BuilderMode::Core;
    let prebuild = mode == BuilderMode::Prebuild;
    // The previous controller can have paused the beam. It skips the
    // work step, then BuilderAI re-enables it for the following turn.
    let Some(stats) = unit_stats(u.unit_type) else {
        return false;
    };
    let controls = &world.game_state.extras.builders;
    let previous = controls.get(&u.id).map(|s| *s);
    let state = previous.filter(|s| s.mode == mode);
    let now = *world.game_state.simulation_time.read();
    if prebuild && state.is_none() {
        prebuild::initialize(world, u, now);
    }
    let mut state = state.unwrap_or(BuilderState {
        mode,
        credit: previous.map_or(0., |s| s.credit),
        ..Default::default()
    });
    if prebuild && state.prebuild.beam.is_none() {
        if let Some(last) = previous.filter(|s| s.mode == BuilderMode::Core) {
            state.prebuild.beam = last.prebuild.beam;
        }
    }
    let hold = !core && unit_has_stance(world, u.id, 6);
    let unlimited = work::unrestricted(world);
    let before = (u.x, u.y, u.rotation, u.elevation);
    let had_plans = !u.build_plans.is_empty();
    if !descending {
        let drag = terrain_drag(world, u);
        integrate_world_velocity(world, out, u, dt, drag);
    }
    let built = if descending {
        // The body has already received its update.
        false
    } else {
        contribute(world, out, u, &mut state.credit, dt, unlimited)
    };
    if !descending && (prebuild || core) {
        prebuild::advance(world, u, &mut state.prebuild, dt);
    }
    if u.elevation >= 0.09 {
        update_flight_wobble(u, now, dt);
        preferred(u, unlimited, state.prebuild.beam, dt);
    }
    let aim = Defense::prepare(world, u, now, dt, prebuild);
    let ground = !unit_movement(u.unit_type).flying;
    if !aim.face(u) && ground {
        preferred(u, unlimited, state.prebuild.beam, dt);
    }
    let (moving, lost) = if prebuild {
        (prebuild::act(world, out, u, &mut state, now, dt), false)
    } else {
        u.update_building = true;
        work_order(world, u, &mut state, hold, unlimited, now, dt)
    };
    if u.build_plans.is_empty() {
        state.blueprint = None;
    }
    // Losing the builder we were assisting ends movement for this frame.
    state.boosting = (!lost).then_some(ground && (stats.boost_when_building || moving));
    if !descending {
        if let Some(boost) = state.boosting.filter(|_| stats.can_boost) {
            // Every vanilla ground builder requests lift while building.
            // The landing index stays lazy unless a descent is requested.
            u.elevation = terrain::LandingPass::default().next_elevation(world, u, boost, dt);
        }
        waypoint::commit(world, u);
        if let Some(mut live) = world.enemies.get_mut(&u.id) {
            live.build_plans.clone_from(&u.build_plans);
            live.update_building = u.update_building;
        }
    }
    controls.insert(u.id, state);
    let fired = aim.fire(world, out, u, !core && unit_has_stance(world, u.id, 1));
    built
        || fired
        || moving
        || !u.build_plans.is_empty()
        || had_plans
        || (u.x, u.y, u.rotation, u.elevation) != before
}

fn work_order(
    world: &DynamicWorld,
    u: &mut EnemyUnit,
    state: &mut BuilderState,
    hold: bool,
    unlimited: bool,
    now: f32,
    dt: f32,
) -> (bool, bool) {
    let core = state.mode == BuilderMode::Core;
    let Some(stats) = unit_stats(u.unit_type) else {
        return (false, false);
    };
    let mut moving = false;
    let mut lost = false;
    let mut player = state
        .player
        .and_then(|lead| leaders::lookup(world, u.team, lead));
    state.player = player.as_ref().map(|lead| lead.lead);
    // The chosen pilot can start a new plan between idle scans, even
    // while the assistant is still copying another builder.
    let leader = player.take_if(|lead| lead.plan.is_some()).or_else(|| {
        state
            .primary
            .and_then(|lead| leaders::lookup(world, u.team, lead))
    });
    state.primary = leader.as_ref().map(|lead| lead.lead);
    if let Some(leader) = leader {
        state.retreat.retreat = 0.;
        state.blueprint = None;
        u.build_plans.clear();
        if let Some(plan) = leader.plan {
            u.build_plans.push(plan);
        } else {
            state.primary = None;
            lost = true;
        }
    } else if (core || u.build_plans.is_empty()) && !hold {
        moving = retreat(world, u, &mut state.retreat, now, dt, true);
    }
    if let Some(p) = u.build_plans.first() {
        if !core {
            state.retreat.retreat = 0.;
        }
        // One interval drives both idle acquisition and the check for
        // a player actively undoing the selected reconstruction.
        if !p.breaking
            && due(&mut state.assist_scan, now, 40.)
            && construction::competing_break(world, None, p.position)
        {
            let pos = p.position;
            u.build_plans.remove(0);
            construction::remove_team_plan(world, u.team, (pos >> 16) as i16, pos as i16);
            return (false, true);
        }
        let valid = if p.breaking {
            construction::replacement::break_allowed(world, u.team, p.position)
        } else {
            work::valid(world, u.team, p)
        };
        if cancelled(world, u, state, p)
            || !valid
            || hold && !unlimited && !at_goal(u, p, stats.build_range - 8.)
        {
            u.build_plans.remove(0);
        } else if !hold {
            let target = live_center(world, p.position);
            let range = (stats.build_range - 2. * unit_hit_size(u.unit_type)).min(1500.);
            let flying = u.elevation >= 0.09;
            steering::approach(world, u, target, range, 20., flying, dt);
            moving = !within(u.x, u.y, target.0, target.1, range);
        }
    } else if !lost {
        if let Some(player) = player.filter(|_| !hold) {
            moving = player.move_toward(world, u, dt);
        }
        if due(&mut state.assist_scan, now, 20.) {
            state.primary = leaders::acquire(world, u);
            if state.mode == BuilderMode::Assist {
                state.player = leaders::nearest_player(world, u);
            }
        }
        if (core || state.mode == BuilderMode::Rebuild) && state.primary.is_none() {
            acquire(world, u, state, hold, unlimited, now);
        }
    }
    (moving, lost)
}
