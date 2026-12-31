//! NetServer replaces plans on receipt. BuilderComp spends whole work
//! updates on one plan at a time, independent of the packet rate.
use super::*;
use crate::{
    game::content::{block_placement, block_requirements},
    network::outbound::FrameEmit,
    state::strategy::PlayerQueue,
};

pub(super) fn receive(
    world: &DynamicWorld,
    player: &SessionPlayer,
    team: u8,
    plans: Vec<BuildPlan>,
    updating: bool,
) {
    let body = session_builder_ref(player);
    let initial = match player.controlled_unit {
        ControlledUnit::Building(pos) => crate::network::buildings::build_tower::credit(world, pos),
        // A different worker never inherits the departing pilot's queue.
        ControlledUnit::Standard(id) => world
            .game_state
            .extras
            .builders
            .get(&id)
            .map_or(0., |s| s.credit),
        ControlledUnit::Core => 0.,
    };
    let mut row = world
        .strategy
        .player_plans
        .entry(player.unit_id)
        .or_default();
    let same = row.player == player.id && row.body == body && row.team == team;
    *row = PlayerQueue {
        player: player.id,
        body,
        team,
        updating,
        credit: if same { row.credit } else { initial },
        plans,
        ..Default::default()
    };
}

/// Very small stock can start one build. With alternatives queued, prefer
/// a site with enough of each resource for a useful stretch of work.
fn funded(
    world: &DynamicWorld,
    rules: &WaveRules,
    queue: &PlayerQueue,
    plan: &BuildPlan,
    stock: &[i32],
) -> bool {
    if plan.breaking || rules.team_rule(queue.team).infinite_resources {
        return true;
    }
    if dynamic_at(world, plan.position)
        .map_or_else(|| base_block(world, plan.position), |t| t.block)
        == plan.block
    {
        let team = effective_building_team(world, plan.position);
        if team == queue.team || (team == 0 && rules.derelict_repair) {
            return true;
        }
    }
    let stuck = queue.stalled.contains(&(plan.breaking, plan.position));
    block_requirements(plan.block)
        .iter()
        .all(|&(item, amount)| {
            let available = stock.get(item).copied().unwrap_or(0);
            (!stuck || available >= amount)
                && ((amount as f32 * rules.build_cost_multiplier).round() <= 0.
                    || available >= amount.min(15))
        })
}

fn select(world: &DynamicWorld, rules: &WaveRules, queue: &mut PlayerQueue, body: player::Builder) {
    if queue.plans.len() < 2 || construction_is_instant(world) {
        return;
    }
    let stock = items_for_team(world, queue.team);
    let mut nearest = f32::MAX;
    let mut best = 0;
    for (index, plan) in queue.plans.iter().enumerate() {
        let (distance, reachable) = body.distance(plan);
        if reachable && funded(world, rules, queue, plan, &stock) {
            queue.plans.rotate_left(index);
            return;
        }
        if reachable && distance < nearest {
            nearest = distance;
            best = index;
        }
    }
    if best > 0 && !body.distance(&queue.plans[0]).1 {
        queue.plans.rotate_left(best);
    }
}

fn discard(queue: &mut PlayerQueue) {
    let p = queue.plans.remove(0);
    queue.initialized.remove(&(p.breaking, p.position));
    queue.stalled.remove(&(p.breaking, p.position));
}

/// A unit obstruction defers an otherwise valid site for one turn. An
/// invalid footprint leaves the queue. Scarce materials leave it waiting.
fn step(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    rules: &WaveRules,
    actor: &mut SessionPlayer,
    queue: &mut PlayerQueue,
    body: player::Builder,
) -> std::io::Result<bool> {
    select(world, rules, queue, body);
    let plan = queue.plans[0].clone();
    let team = queue.team;
    if !construction_is_instant(world) && !body.reaches(plan.position) {
        return Ok(false);
    }
    let p = plan.position;
    let key = (plan.breaking, p);
    let current = dynamic_at(world, p);
    let site = current.as_ref().filter(|t| is_construct_block(t.block));
    let origin = current
        .as_ref()
        .map_or_else(|| base_origin(world, p), |t| t.position);
    if let Some(t) = site {
        if !plan.breaking && !sites::unlocked(world, team, plan.block) {
            return Ok(false);
        }
        if t.team != team
            || (!plan.breaking && (p != origin || t.stored_amount != i32::from(plan.block)))
        {
            discard(queue);
            return Ok(false);
        }
    } else if queue.initialized.contains(&key)
        || if plan.breaking {
            !replacement::break_allowed(world, team, p)
        } else {
            !work::valid(world, team, &plan)
        }
    {
        discard(queue);
        return Ok(false);
    } else if !plan.breaking && work::occupied_by_ground_unit(world, p, plan.block) {
        queue.plans.rotate_left(1);
        return Ok(false);
    }
    let previous = site.map_or(0., |t| t.production_progress);
    apply_authorized(world, actor, std::slice::from_ref(&plan), out, true)?;
    if !plan.breaking && block_placement(plan.block).instant_build {
        discard(queue);
        return Ok(true);
    }
    let pos = if plan.breaking { origin } else { p };
    let speed = rules.build_speed_for(team).max(0.);
    let build = world.pending_builds.get(&pos).map(|row| row.clone());
    let mut changed = false;
    if let Some(pending) = build.filter(|b| {
        b.team == team
            && b.builder.id == actor.id
            && if plan.breaking {
                b.activity == BuildActivity::Deconstruct
            } else {
                b.block == plan.block && b.activity == BuildActivity::Place
            }
    }) {
        queue.initialized.insert(key);
        changed = advance_site(world, out, pending, rules, work::Turn::Player(speed), 0.);
    } else if plan.breaking {
        let op = world.pending_breaks.get(&pos).map(|row| row.clone());
        if let Some(op) = op.filter(|b| b.team == team && b.builder.id == actor.id) {
            queue.initialized.insert(key);
            changed = advance_break(world, out, op, rules, work::Turn::Player(speed));
        }
    }
    if let Some(progress) = world
        .tiles
        .get(&pos)
        .filter(|t| is_construct_block(t.block))
        .map(|t| t.production_progress)
    {
        if (progress - previous).abs() <= 0.000001 {
            queue.stalled.insert(key);
        } else {
            queue.stalled.remove(&key);
        }
    } else if !replacement::pending(world, team, &plan) {
        changed = true;
        queue.initialized.insert(key);
    } else {
        queue.stalled.insert(key);
    }
    Ok(changed)
}

/// Standalone comparisons without a unit group or a building scheduler.
#[cfg(test)]
pub(super) fn advance(world: &DynamicWorld, out: &dyn FrameEmit, delta: f32) -> bool {
    let mut ids: Vec<_> = world
        .strategy
        .player_plans
        .iter()
        .map(|e| *e.key())
        .collect();
    ids.sort_unstable();
    let mut changed = false;
    for id in ids {
        changed |= advance_one(world, out, delta, id);
    }
    changed
}

/// Advance only the current physical builder. A concurrent transfer
/// between the unit and building groups must not spend the new owner's
/// credit through an old reference.
pub(crate) fn player_turn(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    actor: &SessionPlayer,
    delta: f32,
) -> bool {
    let id = actor.unit_id;
    if !world.strategy.player_plans.contains_key(&id) {
        return false;
    }
    let _construction = world.persistence_lock.lock();
    if !world
        .strategy
        .player_plans
        .get(&id)
        .is_some_and(|q| q.player == actor.id && q.body == session_builder_ref(actor))
    {
        return false;
    }
    advance_one(world, out, delta, id)
}

fn advance_one(world: &DynamicWorld, out: &dyn FrameEmit, delta: f32, id: i32) -> bool {
    let mut changed = false;
    let Some(mut queue) = world.strategy.player_plans.get(&id).map(|q| q.clone()) else {
        return false;
    };
    let Some(mut actor) = world.player_sessions.get(&id).map(|s| s.clone()) else {
        crate::network::buildings::plans::detach_player_plans(world, id, queue.player);
        return false;
    };
    let team = player_team(world, &actor);
    if queue.player != actor.id
        || queue.body != session_builder_ref(&actor)
        || queue.team != team
        || actor
            .controlled_unit
            .building_position()
            .is_some_and(|pos| {
                crate::network::buildings::build_tower::pilot(world, pos, &actor).is_none()
            })
        || (actor.controlled_unit == ControlledUnit::Core
            && world.players.get(&id).is_some_and(|s| s.dead))
    {
        crate::network::buildings::plans::detach_player_plans(world, id, queue.player);
        return false;
    }
    // BuilderComp validates even during a power outage. If a helper
    // completed the plan, followers must see an empty queue this turn.
    let builder = player::Builder::resolve(world, &actor, team).filter(|_| queue.updating);
    queue.plans.retain(|p| replacement::pending(world, team, p));
    actor.active_plans.retain(|key| {
        queue
            .plans
            .iter()
            .any(|p| *key == (p.breaking, p.position, p.block))
    });
    if builder.is_some() {
        queue.credit += delta;
        queue.credit = if queue.credit.is_finite() {
            queue.credit.min(10.)
        } else {
            0.
        };
    }
    if let Some(body) = builder.filter(|_| !queue.plans.is_empty()) {
        let rules = world.wave_rules.read().clone();
        let unlimited = construction_is_instant(world);
        let instant = unlimited && rules.instant_build;
        let turns = if instant { queue.plans.len() } else { 10 };
        if unlimited || rules.team_rule(team).infinite_resources || world.cores.contains_key(&team)
        {
            for _ in 0..turns {
                if queue.plans.is_empty() || (!instant && queue.credit < 1.) {
                    break;
                }
                queue.credit -= 1.;
                match step(world, out, &rules, &mut actor, &mut queue, body) {
                    Ok(result) => changed |= result,
                    Err(error) => {
                        warn!("Could not apply builder {} plan: {}", actor.id, error);
                        break;
                    }
                }
            }
        }
    }
    if let ControlledUnit::Standard(id) = actor.controlled_unit {
        // Keep the physical timer when a pilot disconnects, switches
        // workers or takes a checkpoint during a job.
        world
            .game_state
            .extras
            .builders
            .entry(id)
            .or_default()
            .credit = queue.credit.clamp(0., 10.);
    }
    sync_unit_build_plans(
        world,
        &actor,
        &queue.plans,
        queue.updating,
        Some(queue.credit),
    );
    if let Some(mut session) = world
        .player_sessions
        .get_mut(&id)
        .filter(|s| s.id == actor.id)
    {
        session.active_plans = actor.active_plans;
    }
    if let Some(mut row) = world.strategy.player_plans.get_mut(&id) {
        *row = queue;
    }
    changed
}
