//! Resource accounting for partially built tiles. Keep the three values of
//! each ConstructBuild requirement on the tile so a snapshot or checkpoint
//! retains fractional payments as well as whole items still owed.

use super::{consume_requirements_for, is_construct_block};
use crate::game::content::block_requirements;
use crate::network::economy::inventory::items_for_team_mut;
use crate::network::units::WaveRules;
use crate::network::world::{DynamicWorld, PendingBuild};
use std::sync::atomic::Ordering;

fn amounts(world: &DynamicWorld, pending: &PendingBuild) -> Option<Vec<f32>> {
    let tile = world.tiles.get(&pending.position)?;
    (is_construct_block(tile.block)
        && tile.stored_amount == i32::from(pending.block)
        && tile.payload_accum.len() == block_requirements(pending.block).len() * 3)
        .then(|| tile.payload_accum.clone())
}

/// Reset a fractional bill only on an actual direction change. Pausing
/// and resuming the same plan must preserve the outstanding fraction.
pub(super) fn direction(world: &DynamicWorld, position: i32, reverse: bool) {
    use crate::network::buildings::data::BuildingData;
    if let Some(mut tile) = world
        .tiles
        .get_mut(&position)
        .filter(|t| is_construct_block(t.block))
    {
        if matches!(
            tile.building_data.as_deref(),
            Some(BuildingData::Deconstruction)
        ) != reverse
        {
            for row in tile.payload_accum.as_chunks_mut::<3>().0 {
                row[0] = 0.;
                row[1] = 0.;
            }
            tile.building_data = reverse.then(|| Box::new(BuildingData::Deconstruction));
            world.persistence_dirty.store(true, Ordering::Relaxed);
        }
    }
}

/// Progress is accumulated directly as a Java float. Deriving each
/// update from remaining ticks would lose precision at the start of a build.
pub(super) fn advance(
    world: &DynamicWorld,
    pending: &PendingBuild,
    rules: &WaveRules,
    increment: f32,
) -> Option<f32> {
    let (mut progress, mut rows) = world
        .tiles
        .get(&pending.position)
        .filter(|t| is_construct_block(t.block) && t.stored_amount == i32::from(pending.block))
        .map(|t| (t.production_progress, t.payload_accum.clone()))?;
    if increment > 0. {
        if pending.activity == super::BuildActivity::Deconstruct {
            let amount = progress.min(increment);
            progress = (progress - increment).clamp(0., 1.);
            super::dismantle::credit(
                world,
                pending.team,
                pending.block,
                rules,
                amount,
                progress <= 0.,
                &mut rows,
            );
        } else {
            super::work::charge(
                world,
                pending.team,
                pending.block,
                increment,
                rules,
                &mut rows,
                &mut progress,
            );
        }
        if let Some(mut t) = world
            .tiles
            .get_mut(&pending.position)
            .filter(|t| is_construct_block(t.block) && t.stored_amount == i32::from(pending.block))
        {
            t.payload_accum = rows;
        }
    }
    Some(progress)
}

fn free(world: &DynamicWorld, team: u8, rules: &WaveRules) -> bool {
    world.game_state.infinite_resources.load(Ordering::Relaxed)
        || rules.infinite_resources
        || rules.team_rule(team).infinite_resources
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
