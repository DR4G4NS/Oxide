//! Convert the Save1–Save3 map layer to the network layout. IDs stay in
//! the file's content namespace. A client installs that table before it
//! reads the map, and inspect_map resolves it when creating a Rust world.
use super::{advance, entity_content::EntityContent, read_content_names, MAX_WORLD_STREAM_SIZE};
use crate::game::content::{block_size, block_stats};
use byteorder::{BigEndian, ReadBytesExt, WriteBytesExt};
use std::io::{Cursor, Error, ErrorKind, Result};

fn invalid(detail: &'static str) -> Error {
    Error::new(ErrorKind::InvalidData, detail)
}

pub(in crate::engine) fn block_remap(header: &[u8]) -> Result<Vec<i16>> {
    let mut reader = Cursor::new(header);
    let names = read_content_names(&mut reader)?;
    if names[1].is_empty() || reader.position() != header.len() as u64 {
        return Err(invalid("invalid legacy block table"));
    }
    Ok(EntityContent::from_names(&names).blocks().to_vec())
}

pub(in crate::engine) fn resolve(ids: &[i16], block: i16) -> Result<i16> {
    usize::try_from(block)
        .ok()
        .and_then(|id| ids.get(id))
        .copied()
        .filter(|&id| id >= 0)
        .ok_or_else(|| {
            Error::new(
                ErrorKind::Unsupported,
                format!("unavailable legacy block ID {block}"),
            )
        })
}

/// The old item and liquid modules used one byte for both count and ID.
/// Each value occupies four bytes, including the liquid's raw float bits.
fn resources(input: &mut Cursor<&[u8]>, out: &mut Vec<u8>) -> Result<()> {
    let count = input.read_u8()?;
    out.write_u16::<BigEndian>(u16::from(count))?;
    for _ in 0..count {
        out.write_u16::<BigEndian>(u16::from(input.read_u8()?))?;
        out.write_u32::<BigEndian>(input.read_u32::<BigEndian>()?)?;
    }
    Ok(())
}

fn building(chunk: &[u8], block: i16) -> Result<Vec<u8>> {
    let head = crate::engine::save_io::decode_legacy_chunk_header(chunk)
        .ok_or_else(|| invalid("truncated legacy building header"))?;
    let stats = block_stats(block);
    let mut input = Cursor::new(&chunk[head.tail_start..]);
    let bits = 8
        | u8::from(stats.has_items)
        | (u8::from(stats.has_power) << 1)
        | (u8::from(stats.has_liquids) << 2);
    let mut out = Vec::with_capacity(chunk.len() + 16);
    out.push(head.revision);
    out.write_f32::<BigEndian>(head.health)?;
    out.extend_from_slice(&[head.rotation | 0x80, head.team, 3, 1, bits]);
    if stats.has_items {
        resources(&mut input, &mut out)?;
    }
    if stats.has_power {
        let links = input.read_i16::<BigEndian>()?;
        if links < 0 {
            return Err(invalid("negative legacy power link count"));
        }
        out.write_i16::<BigEndian>(links)?;
        for _ in 0..links {
            out.write_i32::<BigEndian>(input.read_i32::<BigEndian>()?)?;
        }
        let status = input.read_f32::<BigEndian>()?;
        out.write_f32::<BigEndian>(if status.is_finite() { status } else { 0. })?;
    }
    if stats.has_liquids {
        resources(&mut input, &mut out)?;
    }
    input.read_u8()?; // consume.valid
    out.extend_from_slice(&[0, 0]); // fresh building, before its first update
    out.extend_from_slice(&input.get_ref()[input.position() as usize..]);
    Ok(out)
}

#[derive(Clone, Copy, Default)]
struct Cell {
    block: i16,
    occupied: bool,
    // Position of a length-prefixed building. Zero marks an ordinary tile
    // or one of the linked cells of another tile.
    offset: u32,
}

fn place(cells: &mut [Cell], width: usize, index: usize, cell: Cell, size: u8) -> Result<()> {
    let size = usize::from(size.max(1));
    let start = (size - 1) / 2;
    let (x, y) = (index % width, index / width);
    if x < start || y < start || x - start + size > width || y - start + size > cells.len() / width
    {
        return Err(invalid("legacy building exceeds map"));
    }
    for row in y - start..y - start + size {
        let pos = row * width + x - start;
        for part in &mut cells[pos..pos + size] {
            if part.occupied {
                return Err(invalid("overlapping legacy buildings"));
            }
            *part = Cell { offset: 0, ..cell };
        }
    }
    cells[index] = cell;
    Ok(())
}

pub(super) fn upgrade_legacy_map_chunks(map: &[u8], remap: &[i16]) -> Result<Vec<u8>> {
    let mut input = Cursor::new(map);
    let width = usize::from(input.read_u16::<BigEndian>()?);
    let height = usize::from(input.read_u16::<BigEndian>()?);
    let total = crate::engine::save_io::checked_map_area(width, height)?;
    let mut output = map[..4].to_vec();
    let mut index = 0usize;
    while index < total {
        let mut floor = input.read_i16::<BigEndian>()?;
        let overlay = input.read_i16::<BigEndian>()?;
        let count = input.read_u8()?;
        if resolve(remap, floor)? == 0 {
            floor = remap
                .iter()
                .position(|&id| id == 33)
                .and_then(|id| i16::try_from(id).ok())
                .ok_or_else(|| invalid("legacy map has no default stone floor"))?;
        }
        resolve(remap, overlay)?;
        output.write_i16::<BigEndian>(floor)?;
        output.write_i16::<BigEndian>(overlay)?;
        output.push(count);
        index += usize::from(count) + 1;
        if index > total {
            return Err(invalid("legacy floor run exceeds map"));
        }
    }
    // A centre may replace cells earlier in row order. Empty runs after
    // that centre must leave its newly created footprint in place.
    let mut cells = vec![Cell::default(); total];
    index = 0;
    while index < total {
        let block = input.read_i16::<BigEndian>()?;
        let id = resolve(remap, block)?;
        if block_stats(id).has_building {
            let offset =
                u32::try_from(input.position()).map_err(|_| invalid("legacy map too large"))?;
            let length = usize::from(input.read_u16::<BigEndian>()?);
            advance(&mut input, length, map.len())?;
            place(
                &mut cells,
                width,
                index,
                Cell {
                    block,
                    occupied: true,
                    offset,
                },
                block_size(id),
            )?;
            index += 1;
        } else {
            let end = index + 1 + usize::from(input.read_u8()?);
            if end > total {
                return Err(invalid("legacy block run exceeds map"));
            }
            for cell in &mut cells[index..end] {
                if !cell.occupied {
                    cell.block = block;
                } else if id != 0 {
                    return Err(invalid("legacy wall overlaps a building"));
                }
            }
            index = end;
        }
    }
    if input.position() != map.len() as u64 {
        return Err(invalid("legacy map region has trailing bytes"));
    }
    index = 0;
    while index < total {
        let cell = cells[index];
        output.write_i16::<BigEndian>(cell.block)?;
        output.push(u8::from(cell.occupied));
        if cell.occupied {
            output.push(u8::from(cell.offset != 0));
            if cell.offset != 0 {
                input.set_position(u64::from(cell.offset));
                let length = usize::from(input.read_u16::<BigEndian>()?);
                let start = input.position() as usize;
                let data = building(&map[start..start + length], resolve(remap, cell.block)?)?;
                output.write_i32::<BigEndian>(data.len() as i32)?;
                output.extend_from_slice(&data);
            }
        } else {
            let start = index;
            while index - start < 255
                && index + 1 < total
                && !cells[index + 1].occupied
                && cells[index + 1].block == cell.block
            {
                index += 1;
            }
            output.push((index - start) as u8);
        }
        if output.len() as u64 > MAX_WORLD_STREAM_SIZE {
            return Err(invalid("legacy map exceeds world limit"));
        }
        index += 1;
    }
    Ok(output)
}

#[test]
fn legacy_canyon_reconstructs_an_entire_nucleus_and_survives_a_current_save() {
    use crate::engine::{
        msav_roundtrip::{load_msav_world, save_msav_world},
        save_io::SaveIO,
    };
    let dir = std::env::var_os("OXIDE_CANYON_FIXTURES").map(std::path::PathBuf::from);
    let (raw, side, x, y, id) = if let Some(root) = dir.as_ref() {
        (
            std::fs::read(root.join("canyon.msav")).unwrap(),
            250,
            124,
            35,
            241,
        )
    } else {
        (
            crate::engine::save_io::tests::legacy_nucleus(),
            7,
            3,
            3,
            341,
        )
    };
    let inspection = SaveIO::read_legacy_save(&raw[..]).unwrap();
    let (_, tiles) = SaveIO::read_map(&raw[..]).unwrap();
    assert_eq!(inspection.tiles, tiles);
    assert_eq!(inspection.version, 2);
    assert_eq!(tiles[(y * i32::from(side) + x) as usize].block_id, id);
    assert_eq!(tiles.iter().filter(|t| t.has_entity).count(), 1);
    let stream = super::replace_map_from_msav(super::embedded_template(), &raw).unwrap();
    let map = super::inspect_map(&stream).unwrap();
    assert_eq!((map.width, map.height), (side, side));
    assert_eq!(map.blocks.iter().filter(|&&b| b == 341).count(), 25);
    assert_eq!(map.buildings.len(), 1);
    let core = &map.buildings[0];
    assert_eq!(core.position, (x << 16) | y);
    assert_eq!((core.team, core.block, core.health), (1, 341, 4000.));
    assert_eq!(core.inventory.len(), 10);
    let mut trace = Vec::new();
    for i in 0..map.blocks.len() {
        for n in [map.floors[i], map.overlays[i], map.blocks[i]] {
            trace.extend_from_slice(&n.to_be_bytes());
        }
        trace.push(u8::from(
            map.block_centers[i] && block_stats(map.blocks[i]).has_building,
        ));
    }
    let world = load_msav_world(&raw, "canyon-original").unwrap();
    let checkpoint = save_msav_world(&world).unwrap();
    let reloaded = load_msav_world(&checkpoint, "canyon-reloaded").unwrap();
    for w in [world, reloaded] {
        let live = w.tiles.get(&core.position).unwrap().clone();
        assert_eq!((live.block, live.team, live.health), (341, 1, 4000.));
        assert_eq!(live.occupied.len(), 25);
        let items = crate::network::economy::items_for_team(&w, 1);
        assert_eq!(items.iter().sum::<i32>(), 20000);
        for id in [0, 1, 2, 3, 6, 7, 9, 10, 11, 12] {
            assert_eq!(items[id], 2000);
        }
    }
    if let Some(root) = dir {
        std::fs::write(root.join("canyon-tiles.bin"), trace).unwrap();
        std::fs::write(root.join("canyon-current.msav"), checkpoint).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const LEGACY_IDS: &[i16] = &[0, 33, 393];
    fn legacy_building() -> (Vec<u8>, Vec<u8>) {
        // A saved table with the assembler at ID 2, an empty floor and
        // two air runs spanning both sides of the five-by-five footprint.
        let mut map = vec![0, 7, 0, 7, 0, 0, 0, 0, 48, 0, 0, 23, 0, 2];
        let mut body = vec![1, 0x03, 0x20, 0x83, 247, 2];
        for (item, amount) in [(0, 456i32), (4, 98)] {
            body.push(item);
            body.extend_from_slice(&amount.to_be_bytes());
        }
        body.extend_from_slice(&2i16.to_be_bytes());
        for link in [0x20003i32, 0x40003] {
            body.extend_from_slice(&link.to_be_bytes());
        }
        body.extend_from_slice(&0.875f32.to_be_bytes());
        body.extend_from_slice(&[1, 9]);
        body.extend_from_slice(&23.25f32.to_be_bytes());
        body.extend_from_slice(&[1, 0xab, 0xcd]);
        map.extend_from_slice(&(body.len() as u16).to_be_bytes());
        map.extend_from_slice(&body);
        map.extend_from_slice(&[0, 0, 23]);
        (map, body)
    }

    #[test]
    fn legacy_map_decodes_each_module_and_reinstates_the_whole_footprint() {
        let raw = legacy_building().0;
        let upgraded = upgrade_legacy_map_chunks(&raw, LEGACY_IDS).unwrap();
        let mut input = Cursor::new(upgraded.as_slice());
        let map = super::super::read_network_map_remapped(&mut input, Some(LEGACY_IDS)).unwrap();
        assert_eq!(input.position(), upgraded.len() as u64);
        assert_eq!(map.floors, [33; 49]);
        assert_eq!(map.buildings.len(), 1);
        for i in 0..49 {
            let inside = (1..6).contains(&(i / 7)) && (1..6).contains(&(i % 7));
            assert_eq!(map.blocks[i], if inside { 393 } else { 0 });
            if inside {
                assert_eq!(map.block_centers[i], i == 24);
            }
        }
        let b = &map.buildings[0];
        assert_eq!(
            (b.team, b.rotation, b.health, b.revision),
            (247, 3, 800., 1)
        );
        assert!(b.enabled);
        assert_eq!(b.inventory, [(0, 456), (4, 98)]);
        assert_eq!(b.power_links, [0x20003, 0x40003]);
        assert_eq!(b.power_status, 0.875);
        assert_eq!(b.liquids, [(9, 23.25)]);
        assert_eq!(b.extra_data, [0xab, 0xcd]);
    }

    #[test]
    fn legacy_map_rejects_truncated_overlapping_and_out_of_range_records() {
        let (mut raw, body) = legacy_building();
        for end in 0..raw.len() {
            assert!(
                upgrade_legacy_map_chunks(&raw[..end], LEGACY_IDS).is_err(),
                "prefix {end}"
            );
        }
        for end in 0..body.len() - 2 {
            assert!(building(&body[..end], 393).is_err(), "building {end}");
        }
        raw[8] = 49;
        assert!(upgrade_legacy_map_chunks(&raw, LEGACY_IDS).is_err());
        raw[8] = 48;
        raw[11] = 0;
        assert!(upgrade_legacy_map_chunks(&raw, LEGACY_IDS).is_err());
        raw[11] = 23;
        let len = raw.len();
        raw[len - 2] = 1;
        assert!(upgrade_legacy_map_chunks(&raw, LEGACY_IDS).is_err());
        raw[len - 2] = 0;
        raw[len - 1] = 24;
        assert!(upgrade_legacy_map_chunks(&raw, LEGACY_IDS).is_err());
        raw[len - 1] = 23;
        raw[13] = 3;
        assert!(upgrade_legacy_map_chunks(&raw, LEGACY_IDS).is_err());
    }
}
