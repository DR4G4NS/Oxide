//! Building.writeBase envelopes the item, power and liquid modules. All
//! subclasses use this layout for map saves, payloads and periodic sync.
use crate::network::{codec::Writes, world::DynamicTile};
use std::io::{Error, ErrorKind, Result};

pub(crate) fn header(out: &mut Vec<u8>, tile: &DynamicTile, mask: u8) -> Result<()> {
    let fields = tile.modifiers;
    if !fields.valid() {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "invalid building time scale",
        ));
    }
    let mask = mask
        | 8
        | (u8::from(fields.time_scale != 1.) << 4)
        | (u8::from(fields.disabled_by.is_some()) << 5);
    out.write_f(super::snapshot::dynamic_tile_health(tile))?;
    out.write_b((tile.rotation & 0x7f) | 128)?;
    out.write_b(tile.team)?;
    out.write_b(if fields.visible_flags == 0 { 3 } else { 4 })?;
    out.write_bool(tile.enabled)?;
    out.write_b(mask)
}

pub(crate) fn finish(
    out: &mut Vec<u8>,
    tile: &DynamicTile,
    efficiency: u8,
    optional: u8,
) -> Result<()> {
    let fields = tile.modifiers;
    if fields.time_scale != 1. {
        out.write_f(fields.time_scale)?;
        out.write_f(fields.remaining_ticks)?;
    }
    if let Some(pos) = fields.disabled_by {
        out.write_i(pos)?;
    }
    // updateConsumption caps optional consumers by the actual efficiency.
    // The disabled branch clears both, even for buildings without consumers.
    let efficiency = if tile.enabled { efficiency } else { 0 };

    // Turrets and flux reactors scale efficiency after optional consumption.
    let sampled =
        tile.enabled && (crate::game::turrets::turret(tile.block).is_some() || tile.block == 323);
    let optional = if sampled {
        optional
    } else {
        optional.min(efficiency)
    };
    // A processor may have changed enabled or the power graph after
    // this building's turn. Both bytes describe the last consumption,
    // including a save made immediately after the edit.
    let values = if let Some(held) = fields.carried {
        held.efficiency
    } else if let Some(value) = fields.base_efficiency {
        [(value * 255.) as u8; 2]
    } else {
        [efficiency, optional]
    };
    out.extend_from_slice(&values);
    if fields.visible_flags != 0 {
        out.write_l(fields.visible_flags as i64)?;
    }
    Ok(())
}

/// Full modules can contain more than the legacy current liquid.
pub(crate) fn has_liquid_input(tile: &DynamicTile) -> bool {
    let mask = crate::game::content::block_stats(tile.block).liquid_filter;
    let present = |(id, n): (i16, f32)| n > 0. && (0..32).contains(&id) && mask & (1 << id) != 0;
    present((tile.stored_liquid, tile.liquid_amount))
        || tile.liquid_inventory.iter().copied().any(present)
}

pub(crate) fn generator_running(tile: &DynamicTile) -> bool {
    let stats = crate::game::content::block_stats(tile.block);
    let has_fuel = stats.item_filter == 0
        || tile.production_progress > 0.
        || tile
            .inventory
            .iter()
            .any(|&(id, n)| n > 0 && (0..32).contains(&id) && stats.item_filter & (1 << id) != 0);
    has_fuel && (stats.liquid_filter == 0 || has_liquid_input(tile))
}

/// PowerModule serializes a fraction. The power network stores energy
/// in absolute units. Keep the source fraction across read/write and
/// payload updates to avoid accumulating conversion error each tick.
pub(crate) fn read_battery(t: &mut DynamicTile, status: f32) {
    let stats = crate::game::content::block_stats(t.block);
    if stats.buffered_power {
        let level = status.clamp(-0.000001, 1.);
        t.power_stored = (stats.power_capacity * level).max(0.);
        if let Some(super::data::BuildingData::Battery(fraction)) = t.building_data.as_deref_mut() {
            *fraction = level;
        } else {
            t.building_data = Some(Box::new(super::data::BuildingData::Battery(level)));
        }
    }
}

pub(crate) fn battery_status(t: &DynamicTile) -> f32 {
    let capacity = crate::game::content::block_stats(t.block).power_capacity;
    if let Some(super::data::BuildingData::Battery(level)) = t.building_data.as_deref() {
        if (level * capacity).max(0.) == t.power_stored {
            return *level;
        }
    }
    (t.power_stored / capacity.max(0.0001)).clamp(0., 1.)
}

/// GeneratorBuild.write includes negative fuel time after an empty update.
pub(crate) fn generator_state(tile: &DynamicTile) -> Option<(f32, f32)> {
    match tile.building_data.as_deref() {
        Some(super::data::BuildingData::LiveGenerator(run)) => Some((run.production, run.time)),
        Some(super::data::BuildingData::Generation { efficiency, time }) => {
            Some((*efficiency, *time))
        }
        _ => None,
    }
}

/// LiquidModule.read changes the current liquid only for a strictly
/// larger amount. An equal second entry leaves the first one selected.
pub(crate) fn read_current_liquid(liquids: &[(i16, f32)]) -> Option<(i16, f32)> {
    liquids
        .iter()
        .rev()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .copied()
}

pub(crate) fn set_liquid(tile: &mut DynamicTile, id: i16, amount: f32) {
    // Keep the legacy mixer output in step with LiquidModule.set, including
    // an explicit drain. Otherwise the next cycle restores the old stock.
    if tile.block == 189 && id == 3 {
        tile.output_liquid_amount = amount.max(0.);
    }
    if tile.stored_liquid >= 0
        && tile.stored_liquid != id
        && tile.liquid_amount > 0.0
        && !tile
            .liquid_inventory
            .iter()
            .any(|&(l, _)| l == tile.stored_liquid)
    {
        tile.liquid_inventory
            .push((tile.stored_liquid, tile.liquid_amount));
    }
    tile.liquid_inventory.retain(|&(l, _)| l != id);
    if amount > 0.0 {
        tile.liquid_inventory.push((id, amount));
        tile.liquid_inventory.sort_unstable_by_key(|e| e.0);
    }
    tile.stored_liquid = id;
    tile.liquid_amount = amount.max(0.0);
}
