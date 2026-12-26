//! Resource accounting for partially built tiles. Keep the three values of
//! each ConstructBuild requirement on the tile so a snapshot or checkpoint
//! retains fractional payments as well as whole items still owed.

use super::{consume_requirements_for, is_construct_block};
use crate::game::content::block_requirements;
use crate::network::core_inventory::core_item_capacity;
use crate::network::economy::inventory::items_for_team_mut;
use crate::network::units::WaveRules;
use crate::network::world::{BuildActivity, DynamicWorld, PendingBuild};
use std::sync::atomic::Ordering;

fn amounts(world: &DynamicWorld, pending: &PendingBuild) -> Option<Vec<f32>> {
    let tile = world.tiles.get(&pending.position)?;
    (is_construct_block(tile.block)
        && tile.stored_amount == i32::from(pending.block)
        && tile.payload_accum.len() == block_requirements(pending.block).len() * 3)
        .then(|| tile.payload_accum.clone())
}

/// The new direction has its own fractional counter. The number of items
/// still owed survives a direction change.
pub(super) fn reset_fraction(world: &DynamicWorld, position: i32) {
    if let Some(mut tile) = world.tiles.get_mut(&position) {
        if is_construct_block(tile.block) {
            for row in tile.payload_accum.as_chunks_mut::<3>().0 {
                row[0] = 0.0;
                row[1] = 0.0;
            }
        }
    }
}

fn free(world: &DynamicWorld, team: u8, rules: &WaveRules) -> bool {
    world.game_state.infinite_resources.load(Ordering::Relaxed)
        || rules.infinite_resources
        || rules.team_rule(team).infinite_resources
}

/// Return the remaining work after this tick, including any resource stall.
/// Direct placements without a ConstructBlock pay in full at completion.
pub(super) fn advance(
    world: &DynamicWorld,
    pending: &PendingBuild,
    rules: &WaveRules,
    total: f32,
    work: f32,
) -> f32 {
    let before = pending.remaining_ticks;
    let reverse = pending.activity == BuildActivity::Deconstruct;
    let next = if reverse {
        (before + work).min(total)
    } else {
        (before - work).max(0.0)
    };
    if next == before || free(world, pending.team, rules) {
        return next;
    }
    let Some(mut rows) = amounts(world, pending) else {
        return next;
    };
    let requirements = block_requirements(pending.block);
    let capacity = if reverse {
        core_item_capacity(world, pending.team)
    } else {
        0
    };
    let mut inventory = items_for_team_mut(world, pending.team);
    let cost = rules.build_cost_multiplier.max(0.0);
    let refund = rules.deconstruct_refund_multiplier.max(0.0);
    let mut allowed = (next - before).abs() / total;

    if !reverse {
        // A requirement with no stock stops the beam even before the
        // fractional cost of that item would add up to one.
        for (&(item, base), row) in requirements.iter().zip(rows.as_chunks::<3>().0) {
            let needed = (base as f32 * cost).round();
            if row[2] <= 0.0 || needed <= 0.0 {
                continue;
            }
            let stock = inventory.get(item).copied().unwrap_or(0).max(0);
            if stock == 0 {
                return before;
            }
            if (stock as f32) < row[2] {
                allowed = allowed.min(((stock as f32 - row[0]) / needed).max(0.0));
            }
        }
    }
    let after = if !reverse && allowed < (before - next) / total {
        (before - allowed * total).max(0.0)
    } else {
        next
    };
    for (&(item, base), row) in requirements.iter().zip(rows.as_chunks_mut::<3>().0) {
        let Some(stock) = inventory.get_mut(item) else {
            continue;
        };
        let price = (base as f32 * cost).round();
        let increment = allowed * price * if reverse { refund } else { 1.0 };
        row[0] += increment;
        row[1] += increment;
        if reverse {
            // Never refund an item the team hasn't paid for. At zero
            // progress settle the rounding remainder of a completed break.
            let paid = (price - row[2]).max(0.0) as i32;
            let leftover = if after >= total {
                ((base as f32 * cost * refund).round() - row[2]).max(0.0) as i32
            } else {
                0
            };
            let returned = (row[0] as i32)
                .max(leftover)
                .min(paid)
                .min(capacity.saturating_sub(*stock).max(0));
            *stock += returned;
            row[2] += returned as f32;
            row[0] = (row[0] - returned as f32).max(0.0);
        } else {
            let taken = (row[0] as i32).min(row[2] as i32).min(*stock).max(0);
            *stock -= taken;
            row[2] -= taken as f32;
            row[0] -= taken as f32;
        }
    }
    drop(inventory);
    if let Some(mut tile) = world.tiles.get_mut(&pending.position) {
        if is_construct_block(tile.block) {
            tile.payload_accum = rows;
        }
    }
    after
}

/// A final payment covers only amounts left after fractional accumulation.
/// Instant builds never created a tile and use the ordinary full-price path.
pub(super) fn settle(world: &DynamicWorld, pending: &PendingBuild, rules: &WaveRules) -> bool {
    if free(world, pending.team, rules) {
        return true;
    }
    let Some(rows) = amounts(world, pending) else {
        return consume_requirements_for(&world.game_state, rules, pending.team, pending.block);
    };
    let mut inventory = items_for_team_mut(world, pending.team);
    let balances = block_requirements(pending.block)
        .iter()
        .zip(rows.as_chunks::<3>().0);
    if balances
        .clone()
        .any(|(&(item, _), row)| inventory.get(item).copied().unwrap_or(0) < row[2] as i32)
    {
        return false;
    }
    for (&(item, _), row) in balances {
        if let Some(stock) = inventory.get_mut(item) {
            *stock -= row[2] as i32;
        }
    }
    true
}
