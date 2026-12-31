//! A BuildPayload embeds Building.writeAll without an outer length. Follow
//! the versioned counts up to the next field, keeping the exact original
//! body for unmodified loads. A carried payload may itself carry another.
use super::{read_saved_building_tail, read_write_base};
use crate::{
    game::{
        content::{block_health, block_stats},
        turrets::turret,
    },
    network::{
        codec::Reads,
        decoders::skip_typeio_object,
        world::{CarriedBuildPayload, DynamicTile},
    },
};
use std::io::{Cursor, Error, ErrorKind, Read, Result, Seek, SeekFrom};

type Bytes<'a> = Cursor<&'a [u8]>;
const LIMIT: usize = 32 * 1024;

fn invalid() -> Error {
    Error::new(ErrorKind::InvalidData, "invalid embedded building data")
}

fn skip(r: &mut Bytes<'_>, n: usize) -> Result<()> {
    let end = (r.position() as usize)
        .checked_add(n)
        .filter(|v| *v <= r.get_ref().len())
        .ok_or_else(invalid)?;
    r.set_position(end as u64);
    Ok(())
}
fn count(r: &mut Bytes<'_>, max: usize) -> Result<usize> {
    let n = r.read_i()? as usize;
    if n > max {
        return Err(invalid());
    }
    Ok(n)
}
fn buffer(r: &mut Bytes<'_>) -> Result<()> {
    let used = r.read_b()?;
    let len = r.read_b()?;
    if used > len || len > 127 {
        return Err(invalid());
    }
    skip(r, 8 * usize::from(len))
}

fn logic(r: &mut Bytes<'_>, block: i16, v: u8) -> Result<()> {
    if v == 0 {
        r.read_utf()?;
        let links = usize::from(r.read_us()?);
        skip(r, 4 * links)?;
    } else {
        let len = count(r, LIMIT)?;
        skip(r, len)?;
    }
    for _ in 0..count(r, 4096)? {
        r.read_utf()?;
        skip_typeio_object(r, 0)?;
    }
    let memory = count(r, LIMIT / 8)?;
    skip(r, 8 * memory)?;
    if v >= 5 || (block == 443 && v >= 2) {
        r.read_s()?;
    }
    if v >= 3 {
        r.read_typeio_string()?;
        r.read_us()?;
    }
    if v >= 4 {
        let waits = usize::from(r.read_us()?);
        skip(r, 6 * waits + 4)?;
    }
    Ok(())
}

/// The JAR measures each initialized fixed-size tail. For any class with
/// variable data, consume its actual entry lengths instead.
fn measure(r: &mut Bytes<'_>, block: i16, v: u8) -> Result<()> {
    let stats = block_stats(block);
    if let Some(t) = turret(block) {
        if v >= 1 {
            skip(r, 8)?;
        }
        if t.item_turret() {
            let entries = usize::from(r.read_b()?);
            skip(r, entries * if v < 2 { 3 } else { 4 })?;
        }
        if t.continuous && v >= 3 {
            skip(r, 4)?;
        }
        return Ok(());
    }
    match block {
        308..=314 | 320..=322 if v == 0 => skip(r, 4)?,
        325..=328 | 335..=338 if v == 0 => {}
        315 | 316 | 323 | 324 if v == 0 => skip(r, stats.empty_tail - 4)?,
        5..=20 => {
            skip(r, 8)?;
            let n = r.read_b()?;
            if n != 255 {
                skip(r, usize::from(n) * if v == 0 { 8 } else { 12 })?;
            }
        }
        257 | 258 | 260 => {
            let n = count(r, 3)?;
            skip(r, n * 4)?;
        }
        261 => {
            for _ in 0..4 {
                buffer(r)?;
            }
        }
        262 | 263 | 293 | 294 => {
            skip(r, 8)?;
            let n = usize::from(r.read_b()?);
            skip(r, 4 * n + usize::from(v > 0))?;
            if block == 262 {
                buffer(r)?;
            }
        }
        264 | 265 => {
            skip(r, 2)?;
            if v == 1 {
                for _ in 0..4 {
                    buffer(r)?;
                }
            }
        }
        268 | 269 => match v {
            1 => {
                for _ in 0..4 {
                    buffer(r)?;
                }
            }
            3 => skip(r, 4)?,
            _ => {}
        },
        270 | 414 if v == 0 => skip(r, 1)?,
        272 | 273 | 339..=344 | 429 | 437..=439 if v == 0 => {}
        // Retired blocks read their historical fields but no longer write them.
        421 => skip(r, 12)?,
        422..=424 => skip(r, 8)?,
        430 | 442 | 445 => {
            let length = usize::from(r.read_us()?);
            skip(r, length)?;
        }
        432..=434 | 443 => logic(r, block, v)?,
        435 | 436 | 444 => {
            let n = count(r, 512)?;
            if v == 0 {
                skip(r, n * 8)?;
            } else {
                for _ in 0..n {
                    skip_typeio_object(r, 0)?;
                }
            }
        }
        437..=439 => {
            if r.read_bool()? {
                skip(r, 36)?;
            }
        }
        440 | 441 => {
            let n = count(r, LIMIT)?;
            skip(r, n)?;
        }
        _ => skip(r, stats.empty_tail)?,
    }
    Ok(())
}

pub(super) fn read<R: Reads + Seek>(
    input: &mut R,
    depth: usize,
    ids: &super::EntityContent,
) -> Result<CarriedBuildPayload> {
    let block = ids.block(input.read_s()?)?;
    let stats = block_stats(block);
    let version = input.read_b()?;
    if !stats.has_building || version > stats.revision {
        return Err(invalid());
    }
    let start = input.stream_position()?;
    let mut bytes = Vec::new();
    input.by_ref().take(LIMIT as u64).read_to_end(&mut bytes)?;
    let mut r = Cursor::new(bytes.as_slice());
    let mut tile = DynamicTile {
        block,
        health: block_health(block),
        ..DynamicTile::default()
    };
    read_write_base(&mut r, &mut tile, ids)?;
    let base = r.position() as usize;
    match block {
        252 => crate::network::buildings::build_tower::read_embedded(&mut r, ids)?.store(&mut tile),
        377..=383 | 386..=396 => {
            crate::network::buildings::unit_block::read_embedded(
                &mut tile, &mut r, version, depth, ids,
            )?;
        }
        398..=409 | 416 | 417 => {
            crate::network::buildings::payload::read(&mut tile, &mut r, version, depth, ids)?
        }
        _ => {
            measure(&mut r, block, version)?;
            read_saved_building_tail(&mut tile, &bytes[base..r.position() as usize], version, ids)?;
        }
    }
    crate::network::buildings::distribution::restore_inventory(&mut tile);
    let end = r.position();
    input.seek(SeekFrom::Start(start + end))?;
    // A loaded conveyor advances its cargo during read. Invalidate
    // cached parent bytes too, including parents behind a unit payload.
    if ids.remapped()
        || !tile.conveyor_items.is_empty()
        || tile.payload.as_deref().is_some_and(rewritten)
    {
        bytes = Vec::new();
    } else {
        bytes.truncate(end as usize);
    }
    Ok(CarriedBuildPayload {
        tile,
        version,
        sync: bytes,
    })
}

fn rewritten(payload: &crate::network::world::CarriedPayload) -> bool {
    use crate::network::world::CarriedPayload;
    match payload {
        CarriedPayload::Build(b) => b.sync.is_empty(),
        CarriedPayload::Unit(u) => u.payloads.iter().any(rewritten),
    }
}
