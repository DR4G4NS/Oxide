//! Message, switch, display and packed canvas I/O for the headless server.
use super::{config, data::BuildingData};
use crate::game::logic_blocks::{logic_stats, LogicStats};
use crate::network::{
    codec::{Reads, Writes},
    world::{DynamicTile, DynamicWorld},
};
use std::io::{Cursor, Error, ErrorKind, Result};

fn invalid() -> Error {
    Error::new(ErrorKind::InvalidData, "invalid logic building data")
}

mod display;
pub(crate) use display::{
    append_display, display_edges, display_queue, display_size, update_display, Display,
};

pub(crate) mod message;
pub(crate) use message::message_config;

pub(crate) fn valid_canvas(block: i16, object: &[u8]) -> bool {
    let len = logic_stats(block).canvas_bytes();
    len > 0 && config::byte_array_payload(object).is_some_and(|data| data.len() == len)
}

fn pixel_bits(bytes: &[u8], start: usize, width: usize) -> u8 {
    let mut value = 0;
    for shift in 0..width {
        let bit = start + shift;
        value |= ((bytes[bit / 8] >> (bit % 8)) & 1) << shift;
    }
    value
}

fn replace_pixel(bytes: &mut [u8], start: usize, width: usize, value: u8) {
    for shift in 0..width {
        let bit = start + shift;
        let mask = 1 << (bit % 8);
        let byte = &mut bytes[bit / 8];
        *byte = (*byte & !mask) | (((value >> shift) & 1) << (bit % 8));
    }
}

pub(crate) fn blank_canvas(stats: LogicStats) -> Vec<u8> {
    let len = stats.canvas_bytes();
    let mut bytes = vec![0; 5 + len];
    bytes[0] = config::TYPEIO_BYTE_ARRAY;
    bytes[1..5].copy_from_slice(&(len as i32).to_be_bytes());
    bytes
}

/// Previous Oxide checkpoints could contain a 3-bit large canvas. Keep all
/// 576 indices by expanding them to the 4-bit format of the official block.
pub(crate) fn restore_canvas(tile: &mut DynamicTile) {
    if tile.block != 441 {
        return;
    }
    let Some(legacy) = config::byte_array_payload(&tile.config).filter(|v| v.len() == 216) else {
        return;
    };
    let stats = logic_stats(tile.block);
    let mut expanded = blank_canvas(stats);
    for i in 0..stats.side * stats.side {
        replace_pixel(
            &mut expanded[5..],
            i * stats.bits,
            stats.bits,
            pixel_bits(legacy, i * 3, 3),
        );
    }
    tile.config = expanded;
}

pub(crate) fn pixel(tile: &DynamicTile, addr: i32) -> Option<u8> {
    let stats = logic_stats(tile.block);
    let index = usize::try_from(addr).ok()?;
    if stats.bits == 0 || index >= stats.side * stats.side {
        return None;
    }
    let data = config::byte_array_payload(&tile.config).filter(|v| v.len() == stats.canvas_bytes());
    Some(data.map_or(0, |bytes| pixel_bits(bytes, index * stats.bits, stats.bits)))
}

pub(crate) fn set_pixel(tile: &mut DynamicTile, addr: i32, value: i32) -> bool {
    let stats = logic_stats(tile.block);
    let Ok(index) = usize::try_from(addr) else {
        return false;
    };
    if stats.bits == 0 || index >= stats.side * stats.side || !(0..stats.colors).contains(&value) {
        return false;
    }
    if !valid_canvas(tile.block, &tile.config) {
        tile.config = blank_canvas(stats);
    }
    replace_pixel(
        &mut tile.config[5..],
        index * stats.bits,
        stats.bits,
        value as u8,
    );
    true
}

pub(crate) fn write_canvas(out: &mut Vec<u8>, tile: &DynamicTile) -> Result<()> {
    let len = logic_stats(tile.block).canvas_bytes();
    out.write_i(len as i32)?;
    if let Some(data) = super::snapshot::canvas_data(tile) {
        out.extend_from_slice(data);
    } else {
        out.resize(out.len() + len, 0);
    }
    Ok(())
}

pub(crate) fn write_display(out: &mut Vec<u8>, tile: &DynamicTile) -> Result<()> {
    if let Some(BuildingData::Display(matrix)) = tile.building_data.as_deref() {
        out.write_bool(true)?;
        for &val in matrix {
            out.write_f(val)?;
        }
        Ok(())
    } else {
        out.write_bool(false)
    }
}

pub(crate) fn read_tail(tile: &mut DynamicTile, raw: &[u8], revision: u8) -> Result<()> {
    let mut input = Cursor::new(raw);
    match tile.block {
        430 | 442 | 445 => message::read(tile, raw)?,
        431 | 446 if revision == 1 && raw.len() == 1 => {
            tile.enabled = input.read_bool()?;
            tile.config = vec![10, u8::from(tile.enabled)];
        }
        437..=439 if revision == 1 => {
            let data = if input.read_bool()? {
                let mut matrix = [0.; 9];
                for v in &mut matrix {
                    *v = input.read_f()?;
                }
                if !matrix.iter().all(|v| v.is_finite()) {
                    return Err(invalid());
                }
                Some(Box::new(BuildingData::Display(matrix)))
            } else {
                None
            };
            if input.position() != raw.len() as u64 {
                return Err(invalid());
            }
            tile.building_data = data;
        }
        431 | 437..=439 | 446 if revision == 0 && raw.is_empty() => (),
        440 | 441 => {
            let n = input.read_i()?;
            if usize::try_from(n).ok() != Some(raw.len() - 4) {
                return Err(invalid());
            }
            if n as usize == logic_stats(tile.block).canvas_bytes() || tile.block == 441 && n == 216
            {
                tile.config = vec![config::TYPEIO_BYTE_ARRAY];
                tile.config.extend_from_slice(raw);
                restore_canvas(tile);
            }
        }
        _ => return Err(invalid()),
    }
    Ok(())
}
