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
    out.write_b(efficiency)?;
    out.write_b(optional)?;
    if fields.visible_flags != 0 {
        out.write_l(fields.visible_flags as i64)?;
    }
    Ok(())
}
