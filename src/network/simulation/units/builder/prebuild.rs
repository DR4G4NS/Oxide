//! Prebuild ships keep their blueprint while gathering its missing materials.
//! Mining, transfers and construction share the normal unit work paths.
use super::*;
use crate::{
    game::content::{block_build_time, block_requirements, block_size, block_stats},
    network::{
        core_inventory::{core_item_capacity, delivery},
        units::mining,
        world::team_core_snapshot,
    },
    state::{game_state::Prebuild, weapons::Armament},
};

fn priority(block: i16) -> u8 {
    match block_stats(block).category {
        1 => 11, // production
        2 => 10, // distribution
        3 => 9,  // liquids
        6 => 8,  // crafting
        _ => 0,
    }
}

/// The world-load pass reverses a stable ascending sort, including ties.
/// Plans created later keep queue order.
pub(crate) fn sort_plans(world: &DynamicWorld) {
    let rules = world.wave_rules.read().clone();
    for entry in &mut world.team_build_plans.write().teams {
        let Ok(team) = u8::try_from(entry.team) else {
            continue;
        };
        if !rules.team_rule(team).prebuild_ai || team_core_snapshot(world, team).is_empty() {
            continue;
        }
        entry.plans.sort_by(|a, b| {
            priority(a.block)
                .cmp(&priority(b.block))
                .then_with(|| block_build_time(a.block).total_cmp(&block_build_time(b.block)))
        });
        entry.plans.reverse();
    }
}

/// This controller is instantiated lazily on the first fallback tick.
pub(super) fn initialize(world: &DynamicWorld, u: &EnemyUnit, now: f32) {
    let phase = {
        let mut effects = world.game_state.extras.destruction.lock();
        let value = effects.rand.next_float() * 40.;
        effects.rand.next_float();
        value
    };
    let mut w = world
        .game_state
        .extras
        .weapons
        .entry(u.id)
        .or_insert_with(|| Armament::new(u.unit_type));
    w.tracking = Default::default();
    w.tracking.scan_time = now - phase;
}

/// BuildingTree.any uses a box half a world unit wider than the footprint
/// on each edge. A diagonal neighbor can therefore connect the plan.
fn adjacent(world: &DynamicWorld, team: u8, p: &TeamBlockPlan) -> bool {
    let width = i32::from(block_size(p.block));
    let x0 = i32::from(p.x) - (width - 1) / 2;
    let y0 = i32::from(p.y) - (width - 1) / 2;
    for y in (y0 - 1).max(0)..=(y0 + width).min(world.height - 1) {
        for x in (x0 - 1).max(0)..=(x0 + width).min(world.width - 1) {
            let cell = (x << 16) | y;
            if effective_block(world, cell) > 0
                && construction::effective_building_team(world, cell) == team
            {
                return true;
            }
        }
    }
    false
}

struct Resources {
    free: bool,
    multiplier: f32,
    stock: Vec<i32>,
}
impl Resources {
    fn for_team(world: &DynamicWorld, team: u8) -> Self {
        let free = work::unrestricted(world);
        let stock = items_for_team(world, team);
        let rules = world.wave_rules.read();
        Self {
            free: free || rules.team_rule(team).infinite_resources,
            multiplier: rules.build_cost_multiplier,
            stock,
        }
    }

    fn amount(&self, item: usize) -> i32 {
        self.stock.get(item).copied().unwrap_or_default()
    }

    fn ready(&self, block: i16) -> bool {
        self.free
            || block_requirements(block)
                .iter()
                .all(|&(item, n)| self.amount(item) >= (n as f32 * self.multiplier).round() as i32)
    }

    fn missing(&self, block: i16) -> Option<i16> {
        block_requirements(block)
            .iter()
            .find(|&&(item, n)| self.amount(item) < (n as f32 * self.multiplier).ceil() as i32)
            .map(|&(item, _)| item as i16)
    }
}

fn choose<'a>(
    world: &DynamicWorld,
    u: &EnemyUnit,
    plans: &'a [TeamBlockPlan],
    items: &Resources,
) -> Option<&'a TeamBlockPlan> {
    let mut best = None;
    let mut score = f32::INFINITY;
    for p in plans {
        if !items.ready(p.block) {
            let index = mining::ore_index(world);
            if !block_requirements(p.block)
                .iter()
                .all(|&(i, _)| index.has_floor_ore(i))
            {
                continue;
            }
        }
        if priority(p.block) != 11 && !adjacent(world, u.team, p) {
            continue;
        }
        let dx = f32::from(p.x) * 8. - u.x;
        let dy = f32::from(p.y) * 8. - u.y;
        let value = (dx * dx + dy * dy).sqrt() - f32::from(priority(p.block)) * 200.;
        if value <= score {
            best = Some(p);
            score = value;
        }
    }
    best.or_else(|| plans.first())
}

pub(super) fn advance(world: &DynamicWorld, u: &EnemyUnit, state: &mut Prebuild, dt: f32) {
    let Some(beam) = state.beam else { return };
    let busy = u.update_building
        && u.build_plans.first().is_some_and(|p| {
            work::unrestricted(world) || at_goal(u, p, unit_build_range(u.unit_type))
        });
    if !busy && !mining::advance_mine_tile(world, u, beam, dt) {
        state.beam = None;
    }
}

fn clear(world: &DynamicWorld, id: i32) {
    if let Some(mut live) = world.enemies.get_mut(&id) {
        live.clear_stack();
    }
}

fn gather(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    u: &mut EnemyUnit,
    state: &mut BuilderState,
    now: f32,
    dt: f32,
) {
    let job = &mut state.prebuild;
    let Some(block) = job.collecting else { return };
    let Some(stats) = unit_stats(u.unit_type) else {
        return;
    };
    if stats.mine_tier < 0 || mining::mine_rate(world, u.team, stats) <= 0. {
        return;
    }
    let Some((core, cx, cy)) = mining::nearest_mining_core(world, u) else {
        return;
    };
    let held = world
        .enemies
        .get(&u.id)
        .and_then(|v| v.items.iter().copied().find(|&(_, n)| n > 0));
    let items = Resources::for_team(world, u.team);
    if !job.mining {
        job.beam = None;
        let Some((item, n)) = held else {
            job.mining = true;
            if items.ready(block) {
                job.collecting = None;
            }
            return;
        };
        if within(u.x, u.y, cx, cy, stats.range) {
            if delivery::at_core(world, u.team, core, item, n, true) > 0 {
                if let Ok(frame) = crate::network::wire::encode_transfer_item_to_frame(
                    u.id, item, n, u.x, u.y, core,
                ) {
                    out.broadcast(frame);
                }
            }
            clear(world, u.id);
            job.mining = true;
            if Resources::for_team(world, u.team).ready(block) {
                job.collecting = None;
            }
        }
        steering::circle(world, u, (cx, cy), stats.range / 1.8, dt);
        return;
    }
    if let Some(item) = items.missing(block) {
        job.last_item = Some(item);
    } else if held.is_none() && items.ready(block) {
        job.collecting = None;
        return;
    }
    let Some(item) = job.last_item else {
        job.mining = false;
        return;
    };
    if !world.wave_rules.read().core_incinerates
        && items.amount(item as usize) >= core_item_capacity(world, u.team)
    {
        clear(world, u.id);
        job.beam = None;
        return;
    }
    if held.is_some_and(|(i, n)| n >= stats.item_capacity || i != item) {
        job.mining = false;
        return;
    }
    if due(&mut state.build_scan, now, 60.) {
        let index = mining::ore_index(world);
        job.ore = if stats.mine_floor {
            index.closest(u.x, u.y, item, false)
        } else {
            None
        };
        if job.ore.is_none() && stats.mine_walls {
            job.ore = index.closest(u.x, u.y, item, true);
        }
    }
    if let Some(pos) = job.ore {
        let (x, y) = unit_plan_world(pos);
        steering::approach(
            world,
            u,
            (x, y),
            stats.mine_range / 2.,
            20.,
            u.elevation >= 0.09,
            dt,
        );
        if within(u.x, u.y, x, y, stats.mine_range)
            && mining::unit_mine_result(world, stats, pos).is_some()
        {
            job.beam = Some(pos);
        }
    }
}

pub(super) fn act(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    u: &mut EnemyUnit,
    state: &mut BuilderState,
    now: f32,
    dt: f32,
) -> bool {
    u.update_building = state.prebuild.collecting.is_none();
    if !u.update_building {
        gather(world, out, u, state, now, dt);
    } else if let Some(plan) = u.build_plans.first() {
        if cancelled(world, u, state, plan) || !work::valid(world, u.team, plan) {
            u.build_plans.remove(0);
        } else {
            let at = live_center(world, plan.position);
            let range = (unit_build_range(u.unit_type) - 20.).min(100.);
            steering::approach(world, u, at, range - 10., 20., u.elevation >= 0.09, dt);
            return !within(u.x, u.y, at.0, at.1, range);
        }
    } else {
        let plans = queue(world, u.team);
        if plans.is_empty()
            || !due(&mut state.build_scan, now, 2.)
            || team_core_snapshot(world, u.team).is_empty()
        {
            return false;
        }
        let items = Resources::for_team(world, u.team);
        let Some(next) = choose(world, u, &plans, &items) else {
            return false;
        };
        let p = from_blueprint(next);
        if work::valid(world, u.team, &p) {
            if !items.ready(p.block) {
                state.prebuild.collecting = Some(p.block);
                state.prebuild.last_item = None;
                state.prebuild.ore = None;
            }
            state.blueprint = Some(p.position);
            u.build_plans.push(p);
        }
    }
    false
}
