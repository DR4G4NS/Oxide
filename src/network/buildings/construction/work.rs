//! Builder units work in whole updates. A partial construction stores the
//! fractional bill and paid totals on the same tile the client receives.
use super::*;
use crate::game::content::{block_build_time, block_requirements, block_size};
use crate::network::outbound::FrameEmit;

/// A unit and an internal BuildTurret proxy share the construction ledger.
#[derive(Clone, Copy)]
pub(crate) struct Worker {
    pub id: BuilderRef,
    pub team: u8,
    /// Applied after the base build speed. Pre-multiplying the two
    /// changes the last bit on boosted and partially powered builders.
    pub multiplier: f32,
}

/// The player owns the queue. A helper can perform the final update on
/// the same site without taking control of that player's future plans.
pub(super) enum Turn {
    Player(f32),
    /// A legacy site without a player update can still receive help.
    Unattended,
    Helper(Worker, f32),
}

/// Completion names the last pilot that actually contributed. A helper
/// receives credit for an entirely autonomous or freshly loaded site.
pub(crate) fn credited(world: &DynamicWorld, position: i32, worker: BuilderRef) -> BuilderRef {
    world
        .tiles
        .get(&position)
        .filter(|t| is_construct_block(t.block))
        .map(|t| t.modifiers.last_builder)
        .filter(|id| *id != BuilderRef::None)
        .unwrap_or(worker)
}

impl Turn {
    pub(super) fn scheduled(rate: f32) -> Self {
        if rate > 0. {
            Self::Player(rate)
        } else {
            Self::Unattended
        }
    }

    pub(super) fn resolve(
        self,
        w: &DynamicWorld,
        p: &SessionPlayer,
        team: u8,
        rules: &WaveRules,
    ) -> (BuilderRef, Option<player::Builder>, f32) {
        match self {
            Self::Unattended => (session_builder_ref(p), None, 0.),
            Self::Player(rate) => (
                session_builder_ref(p),
                player::Builder::resolve(w, p, team),
                rate,
            ),
            Self::Helper(worker, speed) => (
                worker.id,
                Some(player::Builder::helper(speed, worker.multiplier)),
                rules.build_speed_for(team).max(0.),
            ),
        }
    }
}

pub(crate) struct Site {
    pub position: i32,
    pub block: i16,
    pub rotation: u8,
    pub team: u8,
    pub config: Vec<u8>,
    pub occupied: Vec<i32>,
}

pub(crate) enum Progress {
    Blocked,
    Invalid,
    Building,
    Instant,
    Finished(Site),
}

fn allowed(world: &DynamicWorld, team: u8, block: i16) -> bool {
    if !sites::visible(world, team, block) || !sites::unlocked(world, team, block) {
        return false;
    }
    let rules = world.wave_rules.read();
    // Checking every building for every tile of a proposed design is
    // unnecessary unless the team actually has a placement limit.
    if !rules.is_over_placement_limit(block, usize::MAX, team) {
        return true;
    }
    drop(rules);
    let count = live_team_building_count(world, team, block);
    !world
        .wave_rules
        .read()
        .is_over_placement_limit(block, count, team)
}

fn matches_plan(tile: &DynamicTile, team: u8, p: &UnitBuildPlan) -> bool {
    tile.team == team
        && tile.position == p.position
        && is_construct_block(tile.block)
        && tile.stored_amount == i32::from(p.block)
}

/// A plan supplied by a map, a builder or a destroyed tile still has to
/// fit the live footprint and respect core protection and placement limits.
pub(crate) fn valid(world: &DynamicWorld, team: u8, p: &UnitBuildPlan) -> bool {
    if let Some(shared) = world.pending_builds.get(&p.position) {
        if shared.team != team || shared.block != p.block {
            return false;
        }
        if shared.activity != BuildActivity::Idle {
            return shared.activity == BuildActivity::Place;
        }
    }
    if let Some(t) = dynamic_at(world, p.position) {
        if is_construct_block(t.block) {
            return matches_plan(&t, team, p);
        }
    }
    if crate::game::content::block_placement(p.block).instant_build {
        return terrain::permitted(world, team, p);
    }
    if !allowed(world, team, p.block)
        || placement_blocked_by_cores(world, p.position, p.block, team)
    {
        return false;
    }
    block_footprint(world, p.position, p.block).is_some_and(|cells| {
        sites::terrain(world, team, p.block, p.position, p.rotation, &cells)
            && replacement::fits(world, team, p.position, p.block, p.rotation, &cells)
            && cells
                .iter()
                .all(|&cell| !is_construct_block(effective_block(world, cell)))
    })
}

/// Build.checkNoUnitOverlap is a separate gate from footprint validation.
/// Ground units of either team delay a new site, never an existing one.
pub(crate) fn occupied_by_ground_unit(world: &DynamicWorld, position: i32, block: i16) -> bool {
    if !is_construct_block(block) && !crate::game::content::building_check_solid(block, false) {
        return false;
    }
    let (x, y) = building_world_center(position, block);
    let radius = f32::from(block_size(block)) * 4.;
    world.enemies.iter().any(|u| {
        let body = crate::game::content::unit_movement(u.unit_type);
        if u.health <= 0. || !unit_is_grounded(u.elevation) || body.allow_leg_step {
            return false;
        }
        // Tile collision is capped below the cell width. Compare edges
        // in world coordinates so exact contact is not an overlap.
        let width = (body.hit_size * 0.66).min(7.8);
        let left = u.x - width / 2.;
        let bottom = u.y - width / 2.;
        left < x + radius
            && left + width > x - radius
            && bottom < y + radius
            && bottom + width > y - radius
    })
}

pub(crate) fn unrestricted(world: &DynamicWorld) -> bool {
    world.game_state.infinite_resources.load(Ordering::Relaxed)
        || world.wave_rules.read().infinite_resources
}

fn begin(world: &DynamicWorld, out: &dyn FrameEmit, u: Worker, p: &UnitBuildPlan, cells: Vec<i32>) {
    let site = Site {
        position: p.position,
        block: p.block,
        rotation: p.rotation % 4,
        team: u.team,
        config: p.config.clone(),
        occupied: cells,
    };
    install_construct(world, &site, effective_block(world, p.position), 0.);
    if let Ok(frame) =
        encode_begin_place_for_unit(u.id, p.position, p.block, p.rotation, u.team, &[0])
            .and_then(|data| frame_generated_packet(BEGIN_PLACE_PACKET_ID, &data, false))
    {
        out.broadcast_critical(frame);
    }
}

/// Debit only integral items. Carry the fraction over time, cap the
/// cumulative charge at the recipe price and settle the remainder at 100%.
pub(super) fn charge(
    world: &DynamicWorld,
    team: u8,
    block: i16,
    amount: f32,
    rules: &WaveRules,
    rows: &mut [f32],
    progress: &mut f32,
) {
    let req = block_requirements(block);
    if rows.len() != req.len() * 3 {
        return;
    }
    let team_free = rules.team_rule(team).infinite_resources;
    let free = team_free
        || rules.infinite_resources
        || world.game_state.infinite_resources.load(Ordering::Relaxed);
    let mut inventory = items_for_team_mut(world, team);
    // A high-speed build may cross a whole-item boundary on several
    // stacks at once. Check all old balances first, accrue the same step
    // for every stack, then limit progress by each actual debit.
    let mut available = |rows: &mut [f32], mut step: f32, debit: bool| {
        if team_free {
            return step;
        }
        for (&(item, n), row) in req.iter().zip(rows.as_chunks_mut::<3>().0) {
            if row[2] == 0. {
                continue;
            }
            let stock = inventory.get(item).copied().unwrap_or(0).max(0);
            let owed = row[0] as i32;
            if stock == 0 && (n as f32 * rules.build_cost_multiplier).round() != 0. {
                step = 0.;
            } else if owed > 0 {
                let used = owed.min(stock);
                step *= used as f32 / owed as f32;
                row[0] -= used as f32;
                if debit && !free && used > 0 {
                    inventory[item] -= used;
                    row[2] -= used as f32;
                }
            }
        }
        step
    };
    let step = available(rows, amount, false);
    for (&(_, n), row) in req.iter().zip(rows.as_chunks_mut::<3>().0) {
        let price = (n as f32 * rules.build_cost_multiplier).round();
        row[0] += (price * step).min(price - row[1]);
        row[1] = (row[1] + price * step).min(price);
    }
    let step = available(rows, step, true);
    *progress = (*progress + step).clamp(0., 1.);
    if *progress >= 1. && !free {
        for (&(item, _), row) in req.iter().zip(rows.as_chunks_mut::<3>().0) {
            let remaining = row[2] as i32;
            if remaining > 0 {
                if inventory.get(item).copied().unwrap_or(0) < remaining {
                    break;
                }
                inventory[item] -= remaining;
                row[2] = 0.;
            }
        }
    }
}

/// The builder's work is applied before its controller chooses the next
/// order. The placing player's construction loop owns a shared ghost.
pub(crate) fn advance(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    u: &EnemyUnit,
    p: &UnitBuildPlan,
    speed: f32,
) -> Progress {
    contribute(
        world,
        out,
        Worker {
            id: u.id.into(),
            multiplier: 1.,
            team: u.team,
        },
        p,
        speed,
    )
}

/// A disconnected player or a native save can leave an idle entry.
/// After verifying the live site, let an autonomous builder take over
/// its existing material ledger. An active player keeps the reservation.
pub(super) fn claim_idle(world: &DynamicWorld, team: u8, pos: i32, block: i16) {
    world.pending_builds.remove_if(&pos, |_, pending| {
        pending.activity == BuildActivity::Idle && pending.team == team && pending.block == block
    });
}

pub(crate) fn contribute(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    u: Worker,
    p: &UnitBuildPlan,
    speed: f32,
) -> Progress {
    if p.breaking {
        return super::dismantle::advance(world, out, u, p, speed);
    }
    if !matches!(u.id, BuilderRef::Building(_)) && !sites::unlocked(world, u.team, p.block) {
        return Progress::Blocked;
    }
    let rules = world.wave_rules.read().clone();
    let rate = rules.build_speed_for(u.team).max(0.);
    let active = if let Some(t) = world
        .tiles
        .get(&p.position)
        .filter(|t| matches_plan(t, u.team, p))
    {
        if t.site_has_no_ledger() {
            return Progress::Blocked;
        }
        true
    } else {
        false
    };
    if active {
        claim_idle(world, u.team, p.position, p.block);
        let shared = world.pending_builds.get(&p.position).map(|b| b.clone());
        if let Some(mut b) = shared {
            if b.team != u.team || b.block != p.block {
                return Progress::Blocked;
            }
            // Work belongs to this turn, including the last tick on a
            // previous order when the pilot has just reversed direction.
            // Only change the local copy, never the player's next order.
            b.activity = BuildActivity::Place;
            return if advance_site(world, out, b, &rules, Turn::Helper(u, speed), 0.) {
                Progress::Building
            } else {
                Progress::Blocked
            };
        }
    }
    if let Some(mut pending) = world.pending_builds.get_mut(&p.position) {
        if pending.team != u.team
            || pending.block != p.block
            || pending.activity != BuildActivity::Place
        {
            return Progress::Invalid;
        }
        // Player progress is measured in Alpha ticks.
        pending.assist_progress += speed * u.multiplier * rate / 0.5;
        return Progress::Building;
    }
    let instant =
        rules.infinite_resources || world.game_state.infinite_resources.load(Ordering::Relaxed);
    let free = instant || rules.team_rule(u.team).infinite_resources;
    if !active {
        if !valid(world, u.team, p) {
            return Progress::Invalid;
        }
        if occupied_by_ground_unit(world, p.position, p.block) {
            return Progress::Blocked;
        }
        if crate::game::content::block_placement(p.block).instant_build {
            return match terrain::place(world, out, u.id, u.team, p) {
                Ok(()) => Progress::Instant,
                Err(_) => Progress::Invalid,
            };
        }
        if replacement::reuse(world, out, u.id, u.team, p.position, p.block, p.rotation)
            .unwrap_or(false)
        {
            return Progress::Building;
        }
        if !player::stocked(world, u.team, p.block, &rules) {
            return Progress::Blocked;
        }
        let Some(cells) = block_footprint(world, p.position, p.block) else {
            return Progress::Invalid;
        };
        begin(world, out, u, p, cells);
    }
    let Some((mut progress, mut rows, multiplier)) = world
        .tiles
        .get(&p.position)
        .filter(|t| matches_plan(t, u.team, p))
        .map(|t| {
            (
                t.production_progress,
                t.payload_accum.clone(),
                t.modifiers
                    .site_cost_multiplier
                    .unwrap_or(rules.build_cost_multiplier),
            )
        })
    else {
        return Progress::Invalid;
    };
    let cost = block_build_time(p.block) * multiplier;
    let step = if cost > 0. {
        1. / cost * speed * u.multiplier * rate
    } else {
        1.
    };
    charge(
        world,
        u.team,
        p.block,
        step,
        &rules,
        &mut rows,
        &mut progress,
    );
    let finish =
        instant || progress >= 1. && (free || rows.as_chunks::<3>().0.iter().all(|r| r[2] <= 0.));
    let Some(mut tile) = world
        .tiles
        .get_mut(&p.position)
        .filter(|t| matches_plan(t, u.team, p))
    else {
        return Progress::Invalid;
    };
    tile.production_progress = progress;
    resources::store(&mut tile, rows, false);
    world.persistence_dirty.store(true, Ordering::Relaxed);
    if !finish {
        return Progress::Building;
    }
    let occupied = tile.occupied.clone();
    drop(tile);
    if !allowed(world, u.team, p.block) {
        return Progress::Blocked;
    }
    Progress::Finished(Site {
        position: p.position,
        block: p.block,
        team: u.team,
        rotation: p.rotation % 4,
        config: p.config.clone(),
        occupied,
    })
}

/// Control.playSector uses both optional Build.validPlace flags set to
/// false when transplanting a ruin. Footprint and unit checks still run.
pub(crate) fn ruin_fits(world: &DynamicWorld, team: u8, p: &UnitBuildPlan) -> bool {
    {
        let rules = world.wave_rules.read();
        if rules.is_over_placement_limit(p.block, usize::MAX, team)
            && rules.is_over_placement_limit(
                p.block,
                live_team_building_count(world, team, p.block),
                team,
            )
        {
            return false;
        }
    }
    block_footprint(world, p.position, p.block).is_some_and(|cells| {
        sites::terrain(world, team, p.block, p.position, p.rotation, &cells)
            && replacement::fits(world, team, p.position, p.block, p.rotation, &cells)
            && !occupied_by_ground_unit(world, p.position, p.block)
    })
}
