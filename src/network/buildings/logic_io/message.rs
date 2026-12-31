//! MessageBuild holds Java char units. Keep the exact units in the existing
//! TypeIO configuration when a String alone cannot represent the content.
use super::{invalid, logic_stats, DynamicTile, Result};
use crate::network::codec::{decode_modified_utf8_units, encode_modified_utf8_units, Writes};

fn decode(raw: &[u8]) -> Result<Vec<u16>> {
    let [hi, lo, bytes @ ..] = raw else {
        return Err(invalid());
    };
    if usize::from(u16::from_be_bytes([*hi, *lo])) != bytes.len() {
        return Err(invalid());
    }
    decode_modified_utf8_units(bytes)
}

fn parse_config(raw: &[u8]) -> Option<Vec<u16>> {
    let [4, tag, text @ ..] = raw else {
        return None;
    };
    if *tag == 0 {
        return None;
    }
    decode(text).ok()
}

fn normalize(block: i16, units: &mut Vec<u16>) -> Option<()> {
    let stats = logic_stats(block);
    if stats.text == 0 || units.len() > stats.text {
        return None;
    }
    let visible = |&u: &u16| u > 32;
    units.truncate(units.iter().rposition(visible).map_or(0, |i| i + 1));
    units.drain(..units.iter().position(visible).unwrap_or(0));
    let mut lines = 0;
    units.retain(|&u| {
        if u != u16::from(b'\n') {
            return true;
        }
        lines += 1;
        lines <= stats.newlines + 1
    });
    Some(())
}

pub(crate) fn message_config(block: i16, config: &[u8]) -> Option<String> {
    let mut units = parse_config(config)?;
    normalize(block, &mut units)?;
    Some(String::from_utf16_lossy(&units))
}

// A player edit keeps its submitted config, including whitespace trimmed
// by MessageBlock. A processor or save bypasses that normalization.
fn unpaired(tile: &DynamicTile) -> Option<Vec<u16>> {
    let text = tile.message.as_deref()?;
    if !text.contains(char::REPLACEMENT_CHARACTER) {
        return None;
    }
    let mut units = parse_config(&tile.config)?;
    if String::from_utf16_lossy(&units) != text {
        normalize(tile.block, &mut units)?;
        if String::from_utf16_lossy(&units) != text {
            return None;
        }
    }
    Some(units)
}

pub(crate) fn character(tile: &DynamicTile, index: usize) -> Option<u16> {
    if let Some(units) = unpaired(tile) {
        return units.get(index).copied();
    }
    tile.message.as_deref()?.encode_utf16().nth(index)
}

fn write_units(out: &mut Vec<u8>, units: &[u16]) -> Result<()> {
    let bytes = encode_modified_utf8_units(units.iter().copied());
    out.write_us(u16::try_from(bytes.len()).map_err(|_| invalid())?)?;
    out.extend_from_slice(&bytes);
    Ok(())
}

pub(crate) fn write(tile: &DynamicTile, out: &mut Vec<u8>) -> Result<()> {
    if let Some(units) = unpaired(tile) {
        return write_units(out, &units);
    }
    out.write_utf(tile.message.as_deref().unwrap_or_default())
}

pub(crate) fn read(tile: &mut DynamicTile, raw: &[u8]) -> Result<()> {
    let units = decode(raw)?;
    tile.message = Some(String::from_utf16_lossy(&units));
    tile.config = vec![4, 1];
    tile.config.extend_from_slice(raw);
    Ok(())
}

pub(crate) fn print(tile: &mut DynamicTile, text: &[u16]) {
    let units = &text[..text.len().min(logic_stats(tile.block).text)];
    tile.message = Some(String::from_utf16_lossy(units));
    tile.config.clear();
    tile.config.extend_from_slice(&[4, 1]);
    write_units(&mut tile.config, units).expect("message blocks fit a writeUTF payload");
}

pub(crate) fn config(tile: &DynamicTile) -> Result<Vec<u8>> {
    let mut bytes = vec![4, 1];
    if tile.message.is_some() {
        write(tile, &mut bytes)?;
    } else if let Some(mut units) = parse_config(&tile.config) {
        normalize(tile.block, &mut units).ok_or_else(invalid)?;
        write_units(&mut bytes, &units)?;
    } else {
        bytes.write_utf("")?;
    }
    Ok(bytes)
}
