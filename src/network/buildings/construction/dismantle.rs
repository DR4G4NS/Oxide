//! Units undo work in whole builder updates. A partially dismantled
//! structure retains its previous type and outstanding refund on the site.
use super::{
    work::{Progress, Site},
    *,
};
use crate::{
    game::content::{block_build_time, block_health, block_requirements, block_stats},
    network::{
        buildings::data::BuildingData, core_inventory::core_item_capacity, outbound::FrameEmit,
    },
};

fn begin(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    u: work::Worker,
    plan: &UnitBuildPlan,
    pos: i32,
) -> Option<Site> {
    let block = effective_block(world, pos);
    if !replacement::break_allowed(world, u.team, pos) {
        return None;
    }
    let occupied = block_footprint(world, pos, block)?;
    let site = site_for_break(world, u.team, pos, block, occupied);
    if let Ok(frame) = encode_begin_break(u.id, u.team, plan.position)
        .and_then(|b| frame_generated_packet(BEGIN_BREAK_PACKET_ID, &b, false))
    {
        out.broadcast_critical(frame);
    }
    if !block_stats(block).instant_deconstruct {
        materialize(world, &site);
    }
    Some(site)
}

fn site_for_break(
    world: &DynamicWorld,
    team: u8,
    position: i32,
    block: i16,
    occupied: Vec<i32>,
) -> Site {
    let rotation = dynamic_at(world, position).map_or(0, |tile| tile.rotation);
    Site {
        position,
        block,
        rotation,
        team,
        config: vec![0],
        occupied,
    }
}

fn materialize(world: &DynamicWorld, site: &Site) {
    let max = block_health(site.block).max(1.);
    let hp = dynamic_at(world, site.position)
        .map(|t| crate::network::buildings::snapshot::dynamic_tile_health(&t))
        .or_else(|| world.base_buildings.get(&site.position).map(|b| b.health))
        .unwrap_or(max);
    install_construct(world, site, site.block, 1.);
    if let Some(mut t) = world.tiles.get_mut(&site.position) {
        t.health *= (hp / max).clamp(0., 1.);
        t.building_data = Some(Box::new(BuildingData::PausedDeconstruction));
    }
}

pub(super) fn active(world: &DynamicWorld, p: &PendingBreak) -> bool {
    world.tiles.get(&p.position).is_some_and(|t| {
        is_construct_block(t.block) && t.team == p.team && t.stored_amount == i32::from(p.block)
    })
}

/// Materialize the old building on the first actual update. A cancelled
/// request with no work leaves it alone. A partially dismantled site keeps
/// its progress, health ratio and per-item refund balances on the map.
pub(super) fn player_step(
    world: &DynamicWorld,
    p: &PendingBreak,
    rules: &WaveRules,
    amount: f32,
    pilot: Option<BuilderRef>,
) -> Option<f32> {
    if !active(world, p) {
        if effective_block(world, p.position) != p.block {
            return None;
        }
        let site = site_for_break(world, p.team, p.position, p.block, p.occupied.clone());
        materialize(world, &site);
    }
    let (before, mut rows) = {
        let t = world.tiles.get(&p.position)?;
        if t.site_has_no_ledger() {
            return Some(t.production_progress);
        }
        resources::balances(&t, true)
    };
    let next = (before - amount).clamp(0., 1.);
    credit(
        world,
        p.team,
        p.block,
        rules,
        amount.min(before),
        next <= 0.,
        &mut rows,
    );
    let mut t = world.tiles.get_mut(&p.position)?;
    t.production_progress = next;
    resources::store(&mut t, rows, true);
    if let Some(by) = pilot {
        t.modifiers.last_builder = by;
    }
    world.persistence_dirty.store(true, Ordering::Relaxed);
    Some(next)
}

/// Whole items become available during the work. The final update settles
/// rounding on each stack separately, capped by the team's live capacity.
pub(super) fn credit(
    world: &DynamicWorld,
    team: u8,
    block: i16,
    rules: &WaveRules,
    amount: f32,
    done: bool,
    rows: &mut [f32],
) {
    let free =
        rules.infinite_resources || world.game_state.infinite_resources.load(Ordering::Relaxed);
    let capacity = core_item_capacity(world, team);
    let mut inventory = items_for_team_mut(world, team);
    let cost = rules.build_cost_multiplier.max(0.);
    let factor = rules.deconstruct_refund_multiplier.max(0.);
    for (&(item, base), row) in block_requirements(block)
        .iter()
        .zip(rows.as_chunks_mut::<3>().0)
    {
        let price = (cost * base as f32).round();
        row[0] += (amount * factor * price).min(factor * price - row[1]);
        row[1] = (row[1] + price * amount * factor).min(price);
        let Some(stock) = inventory.get_mut(item) else {
            continue;
        };
        let unlocked = crate::network::simulation::campaign::refund(world, item);
        if !unlocked || capacity == 0 {
            if row[0] >= 1. && amount > 0. {
                row[0] -= row[0].floor();
            }
            if done && !free {
                row[2] = (base as f32 * cost * factor).round();
            }
            continue;
        }
        if row[0] >= 1. && amount > 0. {
            // A core can exceed its limit after losing linked storage.
            // The first whole-item refund also corrects that excess, so
            // the receipt and the outstanding balance can both be negative.
            let n = (row[0] as i32).min(capacity.saturating_sub(*stock));
            if !free {
                *stock += n;
            }
            row[2] += n as f32;
            row[0] -= n as f32;
        }
        if done && !free {
            let final_count = (base as f32 * cost * factor).round();
            *stock +=
                ((final_count - row[2]).max(0.) as i32).min(capacity.saturating_sub(*stock).max(0));
            row[2] = final_count;
        }
    }
}

fn finish(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    u: work::Worker,
    pos: i32,
    block: i16,
    occupied: Vec<i32>,
) -> Progress {
    let _ = finish_removal(
        world,
        out,
        Removal {
            unit: work::credited(world, pos, u.id),
            team: u.team,
            block,
            position: pos,
            occupied,
            dynamic: true,
            refund: false,
        },
    );
    Progress::Building
}

pub(super) fn advance(
    world: &DynamicWorld,
    out: &dyn FrameEmit,
    u: work::Worker,
    p: &UnitBuildPlan,
    speed: f32,
) -> Progress {
    let existing = dynamic_at(world, p.position);
    let pos = existing
        .as_ref()
        .map_or_else(|| base_origin(world, p.position), |t| t.position);
    if let Some(t) = existing
        .as_ref()
        .filter(|t| is_construct_block(t.block) && t.team == u.team)
    {
        if t.site_has_no_ledger() {
            return Progress::Blocked;
        }
        if let Ok(block) = i16::try_from(t.stored_amount) {
            work::claim_idle(world, u.team, pos, block);
        }
    }
    if existing
        .as_ref()
        .is_some_and(|v| v.team == u.team && is_construct_block(v.block))
    {
        let turn = work::Turn::Helper(u, speed);
        let pending = world.pending_breaks.get(&pos).map(|v| v.clone());
        let build = world.pending_builds.get(&pos).map(|v| v.clone());
        let rules = world.wave_rules.read().clone();
        let helped = if let Some(op) = pending.filter(|v| v.team == u.team && active(world, v)) {
            Some(advance_break(world, out, op, &rules, turn))
        } else {
            build.filter(|b| b.team == u.team).map(|mut b| {
                b.activity = BuildActivity::Deconstruct;
                advance_site(world, out, b, &rules, turn, 0.)
            })
        };
        if let Some(changed) = helped {
            return if changed {
                Progress::Building
            } else {
                Progress::Blocked
            };
        }
    }
    if world.pending_breaks.contains_key(&pos) || world.pending_builds.contains_key(&pos) {
        return Progress::Blocked;
    }
    let block = if let Some(t) = existing.filter(|t| is_construct_block(t.block)) {
        let Ok(block) = i16::try_from(t.stored_amount) else {
            return Progress::Invalid;
        };
        block
    } else {
        let Some(site) = begin(world, out, u, p, pos) else {
            return Progress::Invalid;
        };
        if block_stats(site.block).instant_deconstruct {
            return finish(world, out, u, pos, site.block, site.occupied);
        }
        site.block
    };
    let Some(((before, mut rows), multiplier)) = world
        .tiles
        .get(&pos)
        .filter(|t| {
            is_construct_block(t.block) && t.team == u.team && t.stored_amount == i32::from(block)
        })
        .map(|t| {
            (
                resources::balances(&t, true),
                t.modifiers.site_cost_multiplier,
            )
        })
    else {
        return Progress::Invalid;
    };
    let rules = world.wave_rules.read().clone();
    let cost = block_build_time(block) * multiplier.unwrap_or(rules.build_cost_multiplier);
    let amount = if cost <= 0. {
        1.
    } else {
        1. / cost * speed * u.multiplier * rules.build_speed_for(u.team).max(0.)
    };
    let next = (before - amount).clamp(0., 1.);
    let done = next <= 0. || work::unrestricted(world);
    credit(
        world,
        u.team,
        block,
        &rules,
        amount.min(before),
        done,
        &mut rows,
    );
    let Some(mut site) = world.tiles.get_mut(&pos).filter(|t| {
        is_construct_block(t.block) && t.team == u.team && t.stored_amount == i32::from(block)
    }) else {
        return Progress::Invalid;
    };
    site.production_progress = next;
    resources::store(&mut site, rows, true);
    world.persistence_dirty.store(true, Ordering::Relaxed);
    if !done {
        return Progress::Building;
    }
    let cells = site.occupied.clone();
    drop(site);
    finish(world, out, u, pos, block, cells)
}
