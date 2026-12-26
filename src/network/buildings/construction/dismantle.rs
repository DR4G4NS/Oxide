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
    u: &EnemyUnit,
    plan: &UnitBuildPlan,
    pos: i32,
) -> Option<Site> {
    let block = effective_block(world, pos);
    let team = effective_building_team(world, pos);
    if block <= 0 || matches!(block, 339..=344) || team != 0 && team != u.team {
        return None;
    }
    let occupied = block_footprint(world, pos, block)?;
    let mut rotation = 0;
    let mut health = block_health(block);
    if let Some(t) = dynamic_at(world, pos) {
        health = crate::network::buildings::snapshot::dynamic_tile_health(&t);
        rotation = t.rotation;
    } else if let Some((_, b)) = world.base_buildings.remove(&pos) {
        health = b.health;
    }
    let site = Site {
        position: pos,
        block,
        rotation,
        team: u.team,
        config: vec![0],
        occupied,
    };
    if let Ok(frame) = encode_begin_break(u.id, u.team, plan.position)
        .and_then(|b| frame_generated_packet(BEGIN_BREAK_PACKET_ID, &b, false))
    {
        out.broadcast_critical(frame);
    }
    if !block_stats(block).instant_deconstruct {
        install_construct(world, &site, block, 1.);
        if let Some(mut t) = world.tiles.get_mut(&pos) {
            t.health *= (health / block_health(block).max(1.)).clamp(0., 1.);
            t.building_data = Some(Box::new(BuildingData::Deconstruction));
        }
    }
    Some(site)
}

/// Whole items become available during the work. The final update settles
/// rounding on each stack separately, capped by the team's live capacity.
fn credit(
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
        if row[0] >= 1. && amount > 0. {
            let n = (row[0] as i32).min(capacity.saturating_sub(*stock).max(0));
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
    u: &EnemyUnit,
    pos: i32,
    block: i16,
    occupied: Vec<i32>,
) -> Progress {
    let _ = finish_removal(
        world,
        out,
        Removal {
            unit: u.id,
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
    u: &EnemyUnit,
    p: &UnitBuildPlan,
    speed: f32,
) -> Progress {
    let existing = dynamic_at(world, p.position);
    let pos = existing
        .as_ref()
        .map_or_else(|| base_origin(world, p.position), |t| t.position);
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
    let Some((before, mut rows, reverse)) = world
        .tiles
        .get(&pos)
        .filter(|t| {
            is_construct_block(t.block) && t.team == u.team && t.stored_amount == i32::from(block)
        })
        .map(|t| {
            (
                t.production_progress,
                t.payload_accum.clone(),
                matches!(
                    t.building_data.as_deref(),
                    Some(BuildingData::Deconstruction)
                ),
            )
        })
    else {
        return Progress::Invalid;
    };
    if !reverse {
        for row in rows.as_chunks_mut::<3>().0 {
            row[0] = 0.;
            row[1] = 0.;
        }
    }
    let rules = world.wave_rules.read().clone();
    let cost = block_build_time(block) * rules.build_cost_multiplier;
    let amount = if cost <= 0. {
        1.
    } else {
        1. / cost * speed * rules.build_speed_for(u.team).max(0.)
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
    site.payload_accum = rows;
    if !reverse {
        site.building_data = Some(Box::new(BuildingData::Deconstruction));
    }
    world.persistence_dirty.store(true, Ordering::Relaxed);
    if !done {
        return Progress::Building;
    }
    let cells = site.occupied.clone();
    drop(site);
    finish(world, out, u, pos, block, cells)
}
