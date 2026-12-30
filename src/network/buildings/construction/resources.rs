//! Resource accounting for partially built tiles. Keep the three values of
//! each ConstructBuild requirement on the tile so a snapshot or checkpoint
//! retains fractional payments as well as whole items still owed.

use super::{consume_requirements_for, is_construct_block};
use crate::game::content::block_requirements;
use crate::network::buildings::data::BuildingData;
use crate::network::economy::inventory::items_for_team_mut;
use crate::network::units::WaveRules;
use crate::network::world::{DynamicTile, DynamicWorld, PendingBuild};
use std::sync::atomic::Ordering;

fn amounts(world: &DynamicWorld, pending: &PendingBuild) -> Option<Vec<f32>> {
    let tile = world.tiles.get(&pending.position)?;
    (is_construct_block(tile.block)
        && tile.stored_amount == i32::from(pending.block)
        && tile.payload_accum.len() == block_requirements(pending.block).len() * 3)
        .then(|| tile.payload_accum.clone())
}

/// Only the first deconstruction update after construction clears the
/// accrued fractions. Switching back spends any credit left on the tile.
/// A request that never gets a work turn must leave both values intact.
pub(super) fn balances(tile: &DynamicTile, reverse: bool) -> (f32, Vec<f32>) {
    let mut rows = tile.payload_accum.clone();
    if reverse && tile.building_data.is_none() {
        for row in rows.as_chunks_mut::<3>().0 {
            row[0] = 0.;
            row[1] = 0.;
        }
    }
    (tile.production_progress, rows)
}

pub(super) fn store(tile: &mut DynamicTile, rows: Vec<f32>, reverse: bool) {
    tile.payload_accum = rows;
    if !reverse {
        tile.building_data = None;
    } else if let Some(data) = tile.building_data.as_deref_mut() {
        *data = BuildingData::Deconstruction;
    } else {
        tile.building_data = Some(Box::new(BuildingData::Deconstruction));
    }
}

impl DynamicTile {
    pub(super) fn site_has_no_ledger(&self) -> bool {
        matches!(
            self.building_data.as_deref(),
            Some(BuildingData::UninitializedConstruction)
        )
    }

    /// Saves and block snapshots carry the same version 1 ledger.
    pub(crate) fn write_site_ledger(&self, out: &mut Vec<u8>) -> std::io::Result<()> {
        use crate::network::codec::Writes;
        let current = i16::try_from(self.stored_amount).unwrap_or(0).max(0);
        out.write_f(self.production_progress.clamp(0., 1.))?;
        out.write_s(self.stored_item.max(0))?;
        out.write_s(current)?;
        let (rows, tail) = self.payload_accum.as_chunks::<3>();
        if !tail.is_empty() || rows.len() > 127 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid construction rows",
            ));
        }
        // A site from an old JSON checkpoint may have no stored balance.
        // An initialized recipe with no costs has a count of zero.
        if self.site_has_no_ledger()
            || rows.is_empty()
                && self.building_data.is_none()
                && (current == 0 || !block_requirements(current).is_empty())
        {
            return out.write_b(255);
        }
        out.write_b(rows.len() as u8)?;
        for &[fraction, total, left] in rows {
            out.write_f(fraction)?;
            out.write_f(total)?;
            out.write_i(left as i32)?;
        }
        Ok(())
    }

    pub(crate) fn actively_breaking(&self) -> bool {
        matches!(
            self.building_data.as_deref(),
            Some(BuildingData::Deconstruction)
        )
    }

    pub(crate) fn finish_site_update(&mut self) -> bool {
        if let Some(data @ BuildingData::Deconstruction) = self.building_data.as_deref_mut() {
            *data = BuildingData::PausedDeconstruction;
            true
        } else {
            false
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
    pilot: Option<super::BuilderRef>,
) -> Option<f32> {
    let reverse = pending.activity == super::BuildActivity::Deconstruct;
    let (mut progress, mut rows) = {
        let tile = world.tiles.get(&pending.position).filter(|t| {
            is_construct_block(t.block) && t.stored_amount == i32::from(pending.block)
        })?;
        if tile.site_has_no_ledger() {
            return Some(tile.production_progress);
        }
        balances(&tile, reverse)
    };
    if increment > 0. || pilot.is_some() {
        if reverse {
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
            store(&mut t, rows, reverse);
            if let Some(by) = pilot {
                t.modifiers.last_builder = by;
            }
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
            *stock -= (row[2] as i32).max(0);
        }
    }
    true
}

#[test]
fn pilot_credit_is_local_to_the_live_site_and_leaves_both_save_formats_unchanged() {
    use super::BuilderRef;
    for boosted in [false, true] {
        let mut tile = DynamicTile {
            team: 1,
            block: super::construct_block_id(217),
            stored_amount: 217,
            payload_accum: vec![0.5, 4., 20.],
            production_progress: 0.1875,
            ..Default::default()
        };
        if boosted {
            tile.modifiers.apply_boost(1.5, 60.);
        }
        let json = serde_json::to_vec(&tile).unwrap();
        let mut native = Vec::new();
        tile.write_site_ledger(&mut native).unwrap();
        for by in [BuilderRef::Unit(-77), BuilderRef::Building(12 << 16 | 4)] {
            tile.modifiers.last_builder = by;
            let encoded = serde_json::to_vec(&tile).unwrap();
            assert_eq!(encoded, json);
            let restored: DynamicTile = serde_json::from_slice(&encoded).unwrap();
            assert_eq!(restored.modifiers.last_builder, BuilderRef::None);
            assert_eq!(restored.production_progress, tile.production_progress);
            assert_eq!(restored.payload_accum, tile.payload_accum);
            let mut saved = Vec::new();
            tile.write_site_ledger(&mut saved).unwrap();
            assert_eq!(saved, native);
        }
    }
}
