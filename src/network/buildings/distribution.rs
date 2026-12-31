//! Item filters, incoming directions and loader links are Building fields.
//! Translate each field to the config or inventory used by the live server
//! after validating the complete subclass body.
use super::config::{CONTENT_ITEM, CONTENT_LIQUID, TYPEIO_CONTENT, TYPEIO_NULL};
use crate::engine::world_stream::entity_content::EntityContent;
use crate::{
    game::content::{item_stats, liquid_stats},
    network::{codec::Reads, world::DynamicTile},
};
use std::io::{Cursor, Error, ErrorKind, Result};

pub(crate) fn invalid(message: &'static str) -> Error {
    Error::new(ErrorKind::InvalidData, message)
}

pub(crate) fn selection(id: i16, kind: u8) -> Result<Vec<u8>> {
    if id == -1 {
        return Ok(vec![TYPEIO_NULL]);
    }
    if !match kind {
        CONTENT_ITEM => item_stats(id).is_some(),
        CONTENT_LIQUID => liquid_stats(id).is_some(),
        _ => false,
    } {
        return Err(invalid("unknown transport selection"));
    }
    let [a, b] = id.to_be_bytes();
    Ok(vec![TYPEIO_CONTENT, kind, a, b])
}

fn finished(rd: &Cursor<&[u8]>) -> Result<()> {
    if rd.position() != rd.get_ref().len() as u64 {
        return Err(invalid("trailing transport data"));
    }
    Ok(())
}

pub(crate) fn skip_legacy_buffers(rd: &mut Cursor<&[u8]>) -> Result<()> {
    for _ in 0..4 {
        let used = rd.read_b()?;
        let slots = rd.read_b()?;
        if used > slots || slots > 127 {
            return Err(invalid("invalid legacy item buffer"));
        }
        for _ in 0..slots {
            rd.read_l()?;
        }
    }
    Ok(())
}

pub(crate) fn read_tail(
    t: &mut DynamicTile,
    extra: &[u8],
    revision: u8,
    ids: &EntityContent,
) -> Result<()> {
    let mut rd = Cursor::new(extra);
    match t.block {
        259 | 279 => {
            let link = rd.read_i()?;
            let cooldown = rd.read_f()?;
            finished(&rd)?;
            if !cooldown.is_finite()
                || cooldown < 0.
                || cooldown > crate::game::building::transport(t.block).unwrap().recharge
            {
                return Err(invalid("invalid stack cooldown"));
            }
            t.stack_link = link;
            t.stack_cooldown = cooldown;
            t.config = vec![TYPEIO_NULL];
        }
        272 | 273 => {
            let dir = if revision == 0 { 0 } else { rd.read_b()? };
            finished(&rd)?;
            if dir >= 4 {
                return Err(invalid("invalid duct direction"));
            }
            t.duct_rec_dir = dir;
            t.config = vec![TYPEIO_NULL];
        }
        264 | 265 | 270 | 274 | 278 | 280 | 282 | 412 | 414 => {
            let id = match t.block {
                270 | 414 if revision == 0 => i16::from(rd.read_b()? as i8),
                274 | 280 if revision == 0 => -1,
                _ => rd.read_s()?,
            };
            let id = match t.block {
                414 => ids.liquid(id)?,
                // 160.5 indexes the live item sequence in DirectionalUnloader.read.
                // 160.9 consults the temporary save registry instead.
                278 if ids.profile == crate::compat_target::SimulationVersion::Previous => id,
                _ => ids.item(id)?,
            };
            let config = selection(
                id,
                if t.block == 414 {
                    CONTENT_LIQUID
                } else {
                    CONTENT_ITEM
                },
            )?;
            let mut offset = 0;
            let mut stale = false;
            match t.block {
                264 | 265 if revision == 1 => skip_legacy_buffers(&mut rd)?,
                278 => offset = rd.read_s()?,
                282 => stale = rd.read_bool()?,
                _ => {}
            }
            finished(&rd)?;
            t.config = config;
            if t.block == 278 {
                t.unloader_offset = offset;
            }
            if t.block == 282 {
                t.stored_item = id;
                t.ammo_units = f32::from(stale);
            }
        }
        268 | 269 => {
            match revision {
                1 => skip_legacy_buffers(&mut rd)?,
                3 => {
                    rd.read_i()?;
                }
                _ => {}
            }
            finished(&rd)?;
            t.inventory.clear();
            t.config = vec![TYPEIO_NULL];
        }
        _ => return Err(invalid("unsupported distribution block")),
    }
    Ok(())
}

/// The base ItemModule owns the cargo in Java. Convert it once for the
/// transport tick, including buildings with no subclass bytes.
pub(crate) fn restore_inventory(t: &mut DynamicTile) {
    match t.block {
        259 | 279 => {
            if t.conveyor_items.is_empty() {
                let capacity = crate::game::content::block_stats(t.block).items.max(0) as usize;
                for (id, n) in std::mem::take(&mut t.inventory) {
                    let room = capacity.saturating_sub(t.conveyor_items.len());
                    let count = room.min(n.max(0) as usize);
                    t.conveyor_items
                        .extend(std::iter::repeat_n((id, 0.), count));
                }
            }
            t.stored_item = t.conveyor_items.first().map_or(-1, |v| v.0);
            t.stored_amount = t.conveyor_items.len() as i32;
            if t.stored_amount > 0 && t.stack_link == -1 {
                t.stack_link = t.position;
            }
        }
        266 | 267 | 272..=276 => {
            t.stored_item = t
                .inventory
                .iter()
                .filter(|(_, n)| *n > 0)
                .map(|(id, _)| *id)
                .min()
                .unwrap_or(-1);
            t.stored_amount = i32::from(t.stored_item >= 0);
            t.inventory.clear();
        }
        268 | 269 => t.inventory.clear(),
        _ => {}
    }
}

pub(crate) fn cargo_filter(t: &DynamicTile) -> i16 {
    match super::config::selected_item(&t.config) {
        Some(value) => value.unwrap_or(-1),
        None if item_stats(t.stored_item).is_some() => t.stored_item,
        None => -1,
    }
}
