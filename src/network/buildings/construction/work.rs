//! Builder units work in whole updates. A partial construction stores the
//! fractional bill and paid totals on the same tile the client receives.
use super::*;
use crate::game::content::{block_build_time, block_requirements, block_size, is_player_buildable};
use crate::network::outbound::FrameEmit;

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
    Finished(Site),
}

fn allowed(world: &DynamicWorld, team: u8, block: i16) -> bool {
    let rules = world.wave_rules.read();
    let sandbox =
        rules.infinite_resources || world.game_state.infinite_resources.load(Ordering::Relaxed);
    let wave = rules.waves_enabled && team == rules.wave_team;
    if !is_player_buildable(block, sandbox) {
        return false;
    }
    // Wave builders can bypass bans but still need a blueprint for this planet.
    if !rules.editor {
        let spec = crate::game::environment::environment(block);
        let b = crate::game::content::block_stats(block);
        if (rules.planet == "serpulo" && !spec.serpulo)
            || (rules.planet == "erekir" && !spec.erekir)
            || !wave
                && (rules.block_banned(block)
                    || b.env_enabled & rules.env == 0
                    || b.env_disabled & rules.env != 0
                    || b.env_required & rules.env != b.env_required)
        {
            return false;
        }
    }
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
        return shared.team == team
            && shared.block == p.block
            && shared.activity == BuildActivity::Place;
    }
    if let Some(t) = dynamic_at(world, p.position) {
        if is_construct_block(t.block) {
            return matches_plan(&t, team, p);
        }
        if t.block == p.block {
            return false;
        }
    }
    if !allowed(world, team, p.block)
        || placement_blocked_by_cores(world, p.position, p.block, team)
    {
        return false;
    }
    block_footprint(world, p.position, p.block).is_some_and(|cells| {
        placement_footprint_is_replaceable(world, &cells, p.block, team)
            && cells
                .iter()
                .all(|&cell| !is_construct_block(effective_block(world, cell)))
    })
}

pub(crate) fn occupied_by_ground_unit(world: &DynamicWorld, p: &UnitBuildPlan) -> bool {
    if !crate::game::content::building_check_solid(p.block, false) {
        return false;
    }
    let (x, y) = building_world_center(p.position, p.block);
    let radius = f32::from(block_size(p.block)) * 4.;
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

fn begin(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    u: &EnemyUnit,
    p: &UnitBuildPlan,
    cells: Vec<i32>,
) {
    let site = Site {
        position: p.position,
        block: p.block,
        rotation: p.rotation,
        team: u.team,
        config: p.config.clone(),
        occupied: cells,
    };
    install_construct(world, &site, 0, 0.);
    if let Ok(frame) =
        encode_begin_place_for_unit(u.id, p.position, p.block, p.rotation, u.team, &[0])
            .and_then(|data| frame_generated_packet(BEGIN_PLACE_PACKET_ID, &data, false))
    {
        out.broadcast_critical(frame);
    }
}

/// Debit only integral items. Carry the fraction over time, cap the
/// cumulative charge at the recipe price and settle the remainder at 100%.
fn charge(
    world: &DynamicWorld,
    team: u8,
    p: &UnitBuildPlan,
    amount: f32,
    rules: &WaveRules,
    rows: &mut [f32],
    progress: &mut f32,
) {
    let req = block_requirements(p.block);
    if rows.len() != req.len() * 3 {
        return;
    }
    let team_free = rules.team_rule(team).infinite_resources;
    let free = team_free
        || rules.infinite_resources
        || world.game_state.infinite_resources.load(Ordering::Relaxed);
    let mut inventory = items_for_team_mut(world, team);
    let mut step = amount;
    if !team_free
        && req
            .iter()
            .zip(rows.as_chunks::<3>().0)
            .any(|(&(item, n), row)| {
                row[2] > 0.
                    && (n as f32 * rules.build_cost_multiplier).round() > 0.
                    && inventory.get(item).copied().unwrap_or(0) <= 0
            })
    {
        step = 0.;
    }
    for (&(item, n), row) in req.iter().zip(rows.as_chunks_mut::<3>().0) {
        let price = (n as f32 * rules.build_cost_multiplier).round();
        row[0] += (price * step).min(price - row[1]);
        row[1] = (row[1] + price * step).min(price);
        if team_free || row[2] <= 0. {
            continue;
        }
        let needed = row[0] as i32;
        if needed <= 0 {
            continue;
        }
        let stock = inventory.get(item).copied().unwrap_or(0).max(0);
        let used = needed.min(stock);
        if used < needed {
            step *= used as f32 / needed as f32;
        }
        row[0] -= used as f32;
        if !free && used > 0 {
            inventory[item] -= used;
            row[2] -= used as f32;
        }
    }
    *progress = (*progress + step).clamp(0., 1.);
    if *progress >= 1. && !free {
        for (&(item, _), row) in req.iter().zip(rows.as_chunks_mut::<3>().0) {
            let remaining = row[2] as i32;
            if remaining > 0 && inventory.get(item).copied().unwrap_or(0) >= remaining {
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
    if p.breaking {
        return super::dismantle::advance(world, out, u, p, speed);
    }
    let rules = world.wave_rules.read().clone();
    let rate = rules.build_speed_for(u.team).max(0.);
    if let Some(mut pending) = world.pending_builds.get_mut(&p.position) {
        if pending.team != u.team
            || pending.block != p.block
            || pending.activity != BuildActivity::Place
        {
            return Progress::Invalid;
        }
        // Player progress is measured in Alpha ticks.
        pending.assist_progress += speed * rate / 0.5;
        return Progress::Building;
    }
    let active = world
        .tiles
        .get(&p.position)
        .is_some_and(|t| matches_plan(&t, u.team, p));
    let instant =
        rules.infinite_resources || world.game_state.infinite_resources.load(Ordering::Relaxed);
    let free = instant || rules.team_rule(u.team).infinite_resources;
    if !active {
        if !valid(world, u.team, p) {
            return Progress::Invalid;
        }
        if occupied_by_ground_unit(world, p) {
            return Progress::Blocked;
        }
        if !free {
            let inventory = items_for_team(world, u.team);
            if block_requirements(p.block).iter().any(|&(item, n)| {
                (n as f32 * rules.build_cost_multiplier).round() > 0.
                    && inventory.get(item).copied().unwrap_or(0) < 1
            }) {
                return Progress::Blocked;
            }
        }
        let Some(cells) = block_footprint(world, p.position, p.block) else {
            return Progress::Invalid;
        };
        begin(world, out, u, p, cells);
    }
    let Some((mut progress, mut rows)) = world
        .tiles
        .get(&p.position)
        .filter(|t| matches_plan(t, u.team, p))
        .map(|t| (t.production_progress, t.payload_accum.clone()))
    else {
        return Progress::Invalid;
    };
    if let Some(mut t) = world.tiles.get_mut(&p.position).filter(|t| {
        matches!(
            t.building_data.as_deref(),
            Some(crate::network::buildings::data::BuildingData::Deconstruction)
        )
    }) {
        for r in rows.as_chunks_mut::<3>().0 {
            r[0] = 0.;
            r[1] = 0.;
        }
        t.building_data = None;
    }
    let cost = block_build_time(p.block) * rules.build_cost_multiplier;
    let step = if cost > 0. {
        1. / cost * speed * rate
    } else {
        1.
    };
    charge(world, u.team, p, step, &rules, &mut rows, &mut progress);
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
    tile.payload_accum = rows;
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
        rotation: p.rotation,
        config: p.config.clone(),
        occupied,
    })
}
