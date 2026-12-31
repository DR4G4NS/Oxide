#![allow(dead_code)]

mod nested;
mod terrain;

use super::world_stream::entity_content::EntityContent;
use byteorder::{BigEndian, ReadBytesExt};
use flate2::read::ZlibDecoder;
use std::collections::HashMap;
use std::io::{Error, ErrorKind, Read};

pub const SAVE_HEADER: &[u8; 4] = b"MSAV";

/// Highest MSAV SaveVersion the current target accepts (Save1..Save13).
pub const MAX_BASELINE_SAVE_VERSION: i32 = crate::compat_target::CURRENT_SAVE_VERSION;
const MAX_REGION_SIZE: usize = 64 * 1024 * 1024;
pub(super) const MAX_MAP_TILES: usize = 4_000_000;

/// SaveVersion bounds each side, including the legacy readers. Retain the
/// server's independent allocation budget for dense maps.
pub(crate) fn checked_map_area(width: usize, height: usize) -> std::io::Result<usize> {
    const MAX_SIDE: usize = 8192;
    width
        .checked_mul(height)
        .filter(|&area| {
            width <= MAX_SIDE && height <= MAX_SIDE && area > 0 && area <= MAX_MAP_TILES
        })
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "map dimensions exceed safety limit"))
}

#[derive(Debug, Clone, PartialEq)]
pub struct SaveMeta {
    pub version: i32,
    pub map_name: String,
    pub description: String,
    pub author: String,
    pub width: u16,
    pub height: u16,
    pub build_version: i32,
    pub waves_count: i32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Tile {
    pub floor_id: i16,
    pub overlay_id: i16,
    pub block_id: i16,
    pub data: i8,
    pub floor_data: i8,
    pub overlay_data: i8,
    pub extra_data: i32,
    pub has_entity: bool,
    pub entity_data: Vec<u8>,
}

pub struct SaveIO;

impl SaveIO {
    pub fn is_msav_header<R: Read>(mut reader: R) -> bool {
        let mut header = [0u8; 4];
        if reader.read_exact(&mut header).is_err() {
            return false;
        }
        &header == SAVE_HEADER
    }
    fn read_utf<R: Read>(reader: &mut R) -> std::io::Result<String> {
        // MSAV tags use Java modified UTF-8 (writeUTF), matching the official
        // SaveVersion.writeStringMap/readStringMap.
        crate::network::codec::read_modified_utf8_public(reader)
    }

    fn read_string_map<R: Read>(reader: &mut R) -> std::io::Result<HashMap<String, String>> {
        let size = reader.read_i16::<BigEndian>()?;
        let mut map = HashMap::new();
        for _ in 0..size {
            let key = Self::read_utf(reader)?;
            let value = Self::read_utf(reader)?;
            map.insert(key, value);
        }
        Ok(map)
    }

    pub(crate) fn validate_patches_region(version: i32, patches: &[u8]) -> Result<(), Error> {
        let vanilla_empty = match version {
            11 => patches == [0u8],
            12 => patches.len() == 12 && patches[4..] == [0, 0, 0, 0, 0, 0, 0, 0],
            13.. => Self::metadata_only_patches(patches),
            _ => true,
        };
        if vanilla_empty {
            Ok(())
        } else {
            Err(Error::new(
                ErrorKind::Unsupported,
                "content changes and external map assets are unsupported",
            ))
        }
    }

    /// An editor-created patch can have a display name and no content.
    /// Check its entire bounded record. No path is opened, cached or exported.
    fn metadata_only_patches(mut bytes: &[u8]) -> bool {
        fn take<'a>(data: &mut &'a [u8], len: usize) -> Option<&'a [u8]> {
            data.split_off(..len)
        }
        fn number(data: &mut &[u8]) -> Option<u32> {
            Some(u32::from_be_bytes(take(data, 4)?.try_into().ok()?))
        }
        fn check(data: &mut &[u8]) -> Option<()> {
            if number(data)? != 2 {
                return None;
            }
            let count = number(data)?;
            if count > 4096 {
                return None;
            }
            for _ in 0..count {
                if take(data, 1)? != [0] {
                    return None;
                }
                let len = u16::from_be_bytes(take(data, 2)?.try_into().ok()?);
                let path = std::str::from_utf8(take(data, len.into())?).ok()?;
                if !path.ends_with(".json")
                    || path.contains(['/', '\\', '\0'])
                    || take(data, 1)? != [1]
                {
                    return None;
                }
                let size = number(data)? as usize;
                #[derive(serde::Deserialize)]
                #[serde(deny_unknown_fields)]
                struct PatchName<'a> {
                    name: &'a str,
                }
                let patch: PatchName<'_> = serde_json::from_slice(take(data, size)?).ok()?;
                if patch.name.is_empty() {
                    return None;
                }
            }
            data.is_empty().then_some(())
        }
        check(&mut bytes).is_some()
    }

    fn read_patches_region<R: Read>(reader: &mut R, version: i32) -> Result<(), Error> {
        let len = Self::checked_length(reader.read_i32::<BigEndian>()?, "patches")?;
        let mut data = vec![0u8; len];
        reader.read_exact(&mut data)?;
        Self::validate_patches_region(version, &data)
    }

    fn legacy_block_remap<R: Read>(reader: &mut R) -> std::io::Result<Vec<i16>> {
        let len = Self::checked_length(reader.read_i32::<BigEndian>()?, "legacy content")?;
        let mut header = vec![0u8; len];
        reader.read_exact(&mut header)?;
        super::world_stream::legacy::block_remap(&header)
    }

    fn skip_region<R: Read>(reader: &mut R) -> std::io::Result<()> {
        let len = Self::checked_length(reader.read_i32::<BigEndian>()?, "region")?;
        Self::skip_bytes(reader, len)
    }

    fn skip_bytes<R: Read>(reader: &mut R, len: usize) -> Result<(), Error> {
        let mut limited = reader.take(len as u64);
        let copied = std::io::copy(&mut limited, &mut std::io::sink())?;
        if copied != len as u64 {
            return Err(Error::new(
                ErrorKind::UnexpectedEof,
                "truncated save region",
            ));
        }
        Ok(())
    }

    fn checked_length(value: i32, label: &str) -> std::io::Result<usize> {
        let len = usize::try_from(value)
            .map_err(|_| Error::new(ErrorKind::InvalidData, format!("negative {label} length")))?;
        if len > MAX_REGION_SIZE {
            return Err(Error::new(
                ErrorKind::InvalidData,
                format!("{label} length exceeds safety limit"),
            ));
        }
        Ok(len)
    }

    fn header_tags<R: Read>(reader: R) -> Result<(i32, HashMap<String, String>), Error> {
        let mut zlib = ZlibDecoder::new(reader);

        let mut magic = [0u8; 4];
        zlib.read_exact(&mut magic)?;
        if &magic != b"MSAV" {
            return Err(Error::new(ErrorKind::InvalidData, "Invalid magic bytes"));
        }

        let version = zlib.read_i32::<BigEndian>()?;
        if !(1..=MAX_BASELINE_SAVE_VERSION).contains(&version) {
            return Err(Error::new(
                ErrorKind::Unsupported,
                format!(
                    "SaveVersion {version} not supported (desktop.jar ships Save1..Save{MAX_BASELINE_SAVE_VERSION})"
                ),
            ));
        }

        let _meta_len = zlib.read_i32::<BigEndian>()?;
        Ok((version, Self::read_string_map(&mut zlib)?))
    }

    /// MapIO identifies a map by its editor title. A saved game instead
    /// records the map played in `mapname` (often "Editor Playtesting").
    pub(crate) fn map_title<R: Read>(reader: R) -> Result<String, Error> {
        let (_, mut tags) = Self::header_tags(reader)?;
        Ok(tags.remove("name").unwrap_or_default())
    }

    pub fn read_meta<R: Read>(reader: R) -> Result<SaveMeta, Error> {
        let (version, map) = Self::header_tags(reader)?;
        Ok(SaveMeta {
            version,
            map_name: map.get("mapname").cloned().unwrap_or_default(),
            description: map.get("description").cloned().unwrap_or_default(),
            author: map.get("author").cloned().unwrap_or_default(),
            width: map.get("width").and_then(|s| s.parse().ok()).unwrap_or(0),
            height: map.get("height").and_then(|s| s.parse().ok()).unwrap_or(0),
            build_version: map.get("build").and_then(|s| s.parse().ok()).unwrap_or(0),
            waves_count: map.get("wave").and_then(|s| s.parse().ok()).unwrap_or(0),
        })
    }

    pub fn read_map<R: Read>(reader: R) -> Result<(SaveMeta, Vec<Tile>), Error> {
        let mut zlib = ZlibDecoder::new(reader);

        let mut magic = [0u8; 4];
        zlib.read_exact(&mut magic)?;
        if &magic != b"MSAV" {
            return Err(Error::new(ErrorKind::InvalidData, "Invalid magic bytes"));
        }

        let version = zlib.read_i32::<BigEndian>()?;
        if !(1..=MAX_BASELINE_SAVE_VERSION).contains(&version) {
            return Err(Error::new(
                ErrorKind::Unsupported,
                format!(
                    "SaveVersion {version} not supported (desktop.jar ships Save1..Save{MAX_BASELINE_SAVE_VERSION})"
                ),
            ));
        }

        // 1. Read meta region
        let _meta_len = zlib.read_i32::<BigEndian>()?;
        let map = Self::read_string_map(&mut zlib)?;

        let meta = SaveMeta {
            version,
            map_name: map.get("mapname").cloned().unwrap_or_default(),
            description: map.get("description").cloned().unwrap_or_default(),
            author: map.get("author").cloned().unwrap_or_default(),
            width: map.get("width").and_then(|s| s.parse().ok()).unwrap_or(0),
            height: map.get("height").and_then(|s| s.parse().ok()).unwrap_or(0),
            build_version: map.get("build").and_then(|s| s.parse().ok()).unwrap_or(0),
            waves_count: map.get("wave").and_then(|s| s.parse().ok()).unwrap_or(0),
        };

        // 2. Regions before the map: official SaveVersion.read order differs by version.
        let mut legacy_blocks = Vec::new();
        if version <= 3 {
            legacy_blocks = Self::legacy_block_remap(&mut zlib)?;
        } else if version <= 10 {
            Self::skip_region(&mut zlib)?;
        } else if version == 11 {
            Self::skip_region(&mut zlib)?;
            Self::read_patches_region(&mut zlib, version)?;
        } else {
            Self::read_patches_region(&mut zlib, version)?;
            Self::skip_region(&mut zlib)?;
        }

        // 3. Map region (format depends on the save version)
        let (_width, _height, tiles) = Self::read_map_region(&mut zlib, version, &legacy_blocks)?;

        Ok((meta, tiles))
    }

    /// Shared map-region reader dispatching on the save version. The floor
    /// plus overlay RLE section is identical for every version (official
    /// SaveVersion.readMap / LegacySaveVersion.readMap), while the block
    /// section differs by version (legacy short-chunk vs modern i32-prefixed
    /// building chunks, see the per-version readers below).
    fn read_map_region<R: Read>(
        zlib: &mut R,
        version: i32,
        legacy_blocks: &[i16],
    ) -> Result<(u16, u16, Vec<Tile>), Error> {
        let _map_len = zlib.read_i32::<BigEndian>()?;
        let width = zlib.read_u16::<BigEndian>()?;
        let height = zlib.read_u16::<BigEndian>()?;
        let total = checked_map_area(width.into(), height.into())?;
        let mut tiles = vec![Tile::default(); total];

        Self::read_map_floors(zlib, total, &mut tiles)?;

        match version {
            1..=3 => Self::read_map_blocks_legacy(zlib, total, &mut tiles, legacy_blocks)?,
            // Save4..Save9 use ShortChunkSaveVersion (u16 chunks); Save10
            // extends SaveVersion (i32 chunks) — round-73 M1 dispatch fix.
            4..=9 => Self::read_map_blocks_short(zlib, total, &mut tiles)?,
            _ => Self::read_map_blocks_modern(zlib, total, &mut tiles)?,
        }
        Ok((width, height, tiles))
    }

    /// 4.a Floor and overlay with consecutive-run compression (identical in
    /// every save version). This inspection API returns file IDs. The
    /// hosting conversion applies the default floor before placement.
    fn read_map_floors<R: Read>(
        zlib: &mut R,
        total: usize,
        tiles: &mut [Tile],
    ) -> std::io::Result<()> {
        let mut i = 0;
        while i < total {
            let floor_id = zlib.read_i16::<BigEndian>()?;
            let overlay_id = zlib.read_i16::<BigEndian>()?;
            let consecutives = zlib.read_u8()?;

            tiles[i].floor_id = floor_id;
            tiles[i].overlay_id = overlay_id;

            let run_end = (i + consecutives as usize + 1).min(total);
            for tile in tiles.iter_mut().take(run_end).skip(i + 1) {
                tile.floor_id = floor_id;
                tile.overlay_id = overlay_id;
            }
            i += consecutives as usize + 1;
        }
        Ok(())
    }

    /// 4.b Block section of v11+ maps (`SaveVersion.readMap`): packed byte,
    /// i32-prefixed building chunks.
    fn read_map_blocks_modern<R: Read>(
        zlib: &mut R,
        total: usize,
        tiles: &mut [Tile],
    ) -> std::io::Result<()> {
        let mut i = 0;
        while i < total {
            let block_id = zlib.read_i16::<BigEndian>()?;
            let packed = zlib.read_i8()?;

            let had_entity = (packed & 1) != 0;
            let had_data = (packed & 4) != 0;

            let mut data = 0;
            let mut floor_data = 0;
            let mut overlay_data = 0;
            let mut extra_data = 0;

            if had_data {
                data = zlib.read_i8()?;
                floor_data = zlib.read_i8()?;
                overlay_data = zlib.read_i8()?;
                extra_data = zlib.read_i32::<BigEndian>()?;
            }

            let mut is_center = true;
            if had_entity {
                is_center = zlib.read_u8()? != 0;
            }

            tiles[i].block_id = block_id;
            tiles[i].data = data;
            tiles[i].floor_data = floor_data;
            tiles[i].overlay_data = overlay_data;
            tiles[i].extra_data = extra_data;
            tiles[i].has_entity = had_entity;

            if had_entity {
                if is_center {
                    let chunk_len =
                        Self::checked_length(zlib.read_i32::<BigEndian>()?, "entity chunk")?;
                    let mut chunk_data = vec![0u8; chunk_len];
                    zlib.read_exact(&mut chunk_data)?;
                    tiles[i].entity_data = chunk_data;
                }
            } else if !had_data {
                let consecutives = zlib.read_u8()?;
                let run_end = (i + consecutives as usize + 1).min(total);
                for tile in tiles.iter_mut().take(run_end).skip(i + 1) {
                    tile.block_id = block_id;
                }
                i += consecutives as usize;
            }
            i += 1;
        }
        Ok(())
    }

    /// Block section of v4-10 maps (`ShortChunkSaveVersion.readMap`): packed
    /// byte with the entity (1), old-data (2) and new-data (4) bits; building
    /// chunks are u16-prefixed (`readLegacyShortChunk`).
    fn read_map_blocks_short<R: Read>(
        zlib: &mut R,
        total: usize,
        tiles: &mut [Tile],
    ) -> std::io::Result<()> {
        let mut i = 0;
        while i < total {
            let block_id = zlib.read_i16::<BigEndian>()?;
            let packed = zlib.read_i8()?;

            let had_entity = (packed & 1) != 0;
            let had_data_old = (packed & 2) != 0;
            let had_data = (packed & 4) != 0;

            let mut data = 0;
            let mut floor_data = 0;
            let mut overlay_data = 0;
            let mut extra_data = 0;

            if had_data {
                data = zlib.read_i8()?;
                floor_data = zlib.read_i8()?;
                overlay_data = zlib.read_i8()?;
                extra_data = zlib.read_i32::<BigEndian>()?;
            }

            let mut is_center = true;
            if had_entity {
                is_center = zlib.read_u8()? != 0;
            }

            tiles[i].block_id = block_id;
            tiles[i].data = data;
            tiles[i].floor_data = floor_data;
            tiles[i].overlay_data = overlay_data;
            tiles[i].extra_data = extra_data;
            tiles[i].has_entity = had_entity;

            if had_entity {
                if is_center {
                    // ShortChunkSaveVersion: u16 length prefix.
                    let chunk_len = zlib.read_u16::<BigEndian>()? as usize;
                    let mut chunk_data = vec![0u8; chunk_len];
                    zlib.read_exact(&mut chunk_data)?;
                    tiles[i].entity_data = chunk_data;
                }
            } else if had_data_old {
                // The old data format was a single block-specific byte
                // (official: tile.setBlock(block); tile.data = readByte()).
                tiles[i].data = zlib.read_i8()?;
            } else if !had_data {
                let consecutives = zlib.read_u8()?;
                let run_end = (i + consecutives as usize + 1).min(total);
                for tile in tiles.iter_mut().take(run_end).skip(i + 1) {
                    tile.block_id = block_id;
                }
                i += consecutives as usize;
            }
            i += 1;
        }
        Ok(())
    }

    /// Block section of v1-3 maps (`LegacySaveVersion.readMap`): no packed
    /// byte.  A legacy short chunk (u16 length) follows every block that has
    /// a building (the official reader dispatches on `block.hasBuilding()`);
    /// every other block is followed by a run byte.  Legacy chunk payloads
    /// use the old base header (u16 health, nibble-packed team/rotation) and
    /// are preserved raw in `Tile::entity_data` — the subclass bytes are not
    /// decoded by this layer.
    fn read_map_blocks_legacy<R: Read>(
        zlib: &mut R,
        total: usize,
        tiles: &mut [Tile],
        ids: &[i16],
    ) -> std::io::Result<()> {
        let mut i = 0;
        while i < total {
            let block_id = zlib.read_i16::<BigEndian>()?;
            tiles[i].block_id = block_id;

            let modern = super::world_stream::legacy::resolve(ids, block_id)?;
            if crate::game::content::block_stats(modern).has_building {
                let chunk_len = zlib.read_u16::<BigEndian>()? as usize;
                let mut chunk_data = vec![0u8; chunk_len];
                zlib.read_exact(&mut chunk_data)?;
                tiles[i].has_entity = true;
                tiles[i].entity_data = chunk_data;
            } else {
                let consecutives = zlib.read_u8()?;
                let run_end = i + usize::from(consecutives) + 1;
                if run_end > total {
                    return Err(Error::new(
                        ErrorKind::InvalidData,
                        "legacy block run exceeds map",
                    ));
                }
                for tile in tiles.iter_mut().take(run_end).skip(i + 1) {
                    tile.block_id = block_id;
                }
                i += consecutives as usize;
            }
            i += 1;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// MSAV LEGACY READER (SOL-008): full parse of v1-v3 saves.  Official layout
// (versions/LegacySaveVersion.java, Save1/Save2/Save3.java): the deflated
// stream is "MSAV" + i32 version + exactly four regions — meta (StringMap),
// content (header), map, entities — with no patches/markers/custom regions.
// ---------------------------------------------------------------------------

/// One v3 team build plan (`Save3.readEntities`): position, rotation, block
/// and the RAW i32 config the legacy format stored (newer versions wrap the
/// config in TypeIO; v3 does not).
#[derive(Debug, Clone, PartialEq)]
pub struct LegacyPlan {
    pub team: i32,
    pub x: i16,
    pub y: i16,
    pub rotation: i16,
    pub block: i16,
    pub config: i32,
}

/// A v1-v3 MSAV map retains raw building chunks and the optional v3 plans.
/// Both vanilla profiles skip the obsolete world entities in these versions.
/// The result records their count and warns when the file contains groups.
#[derive(Debug, Clone)]
pub struct LegacySaveInfo {
    pub version: i32,
    pub meta: SaveMeta,
    pub width: u16,
    pub height: u16,
    pub tiles: Vec<Tile>,
    /// v3 team build plans (empty for v1/v2, which have no plans table).
    pub team_plans: Vec<LegacyPlan>,
    /// Number of legacy world-entity chunks skipped (`readLegacyEntities`).
    pub skipped_entity_chunks: usize,
    /// Explicit unsupported-legacy-data warnings.
    pub warnings: Vec<String>,
}

impl SaveIO {
    /// Reads legacy metadata, map data and team plans. Validate the full
    /// entities region before returning, including chunks skipped by vanilla.
    pub fn read_legacy_save<R: Read>(reader: R) -> Result<LegacySaveInfo, Error> {
        let mut zlib = ZlibDecoder::new(reader);

        let mut magic = [0u8; 4];
        zlib.read_exact(&mut magic)?;
        if &magic != b"MSAV" {
            return Err(Error::new(ErrorKind::InvalidData, "Invalid magic bytes"));
        }

        let version = zlib.read_i32::<BigEndian>()?;
        if !(1..=3).contains(&version) {
            return Err(Error::new(
                ErrorKind::Unsupported,
                format!("Version {version} is not a legacy (v1-v3) save"),
            ));
        }

        // 1. Meta region (same StringMap layout in every version).
        let _meta_len = zlib.read_i32::<BigEndian>()?;
        let map = Self::read_string_map(&mut zlib)?;
        let meta = SaveMeta {
            version,
            map_name: map.get("mapname").cloned().unwrap_or_default(),
            description: map.get("description").cloned().unwrap_or_default(),
            author: map.get("author").cloned().unwrap_or_default(),
            width: map.get("width").and_then(|s| s.parse().ok()).unwrap_or(0),
            height: map.get("height").and_then(|s| s.parse().ok()).unwrap_or(0),
            build_version: map.get("build").and_then(|s| s.parse().ok()).unwrap_or(0),
            waves_count: map.get("wave").and_then(|s| s.parse().ok()).unwrap_or(0),
        };

        // Keep the caller-visible IDs in their original namespace. The
        // building bit which determines framing belongs to the live block.
        let ids = Self::legacy_block_remap(&mut zlib)?;
        let (width, height, tiles) = Self::read_map_region(&mut zlib, version, &ids)?;

        // 4. Entities region (bounded by its length prefix, like the
        // official `readRegion` length check).
        let entities_len = Self::checked_length(zlib.read_i32::<BigEndian>()?, "entities")?;
        let mut limited = zlib.take(entities_len as u64);
        let mut warnings = Vec::new();

        let team_plans = if version == 3 {
            Self::read_legacy_team_plans(&mut limited)?
        } else {
            Vec::new()
        };
        let (groups, skipped) = Self::read_legacy_entity_groups(&mut limited)?;
        if limited.limit() != 0 {
            return Err(Error::new(
                ErrorKind::InvalidData,
                format!(
                    "legacy entities region length mismatch: {} bytes unread",
                    limited.limit()
                ),
            ));
        }
        if groups > 0 {
            warnings.push(format!(
                "unsupported legacy entity data: {skipped} world-entity chunks in {groups} group(s) skipped as in vanilla"
            ));
        }

        Ok(LegacySaveInfo {
            version,
            meta,
            width,
            height,
            tiles,
            team_plans,
            skipped_entity_chunks: skipped,
            warnings,
        })
    }

    /// `Save3.readEntities` team table: i32 team count, per team an i32 id,
    /// an i32 plan count and plans of x/y/rotation/block shorts plus a RAW
    /// i32 config (no TypeIO wrapper in v3).
    fn read_legacy_team_plans<R: Read>(reader: &mut R) -> Result<Vec<LegacyPlan>, Error> {
        let team_count = reader.read_i32::<BigEndian>()?;
        if !(0..=256).contains(&team_count) {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "invalid legacy team count",
            ));
        }
        let mut plans = Vec::new();
        let mut budget = super::typeio::PLAN_BUDGET;
        for _ in 0..team_count {
            let team = reader.read_i32::<BigEndian>()?;
            let plan_count = super::typeio::plan_count(reader, &mut budget)?;
            for _ in 0..plan_count {
                plans.push(LegacyPlan {
                    team,
                    x: reader.read_i16::<BigEndian>()?,
                    y: reader.read_i16::<BigEndian>()?,
                    rotation: reader.read_i16::<BigEndian>()?,
                    block: reader.read_i16::<BigEndian>()?,
                    config: reader.read_i32::<BigEndian>()?,
                });
            }
        }
        Ok(plans)
    }

    /// LegacySaveVersion skips every unsigned-short chunk. Both inspection
    /// and live import must consume those bytes before trusting the plans.
    pub(super) fn read_legacy_entity_groups<R: Read>(reader: &mut R) -> Result<(u8, usize), Error> {
        let groups = reader.read_u8()?;
        let mut skipped = 0usize;
        for _ in 0..groups {
            let amount = reader.read_i32::<BigEndian>()?;
            if !(0..=1_000_000).contains(&amount) {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "invalid legacy entity group size",
                ));
            }
            for _ in 0..amount {
                let chunk_len = reader.read_u16::<BigEndian>()? as usize;
                Self::skip_bytes(reader, chunk_len)?;
                skipped += 1;
            }
        }
        Ok((groups, skipped))
    }
}

/// Decoded header of a v1-v3 legacy building chunk (the `LegacySaveVersion`
/// chunk body `[u8 revision][u16 health][i8 packedrot][...]`).  The team is
/// the high nibble of `packedrot` (arc `Pack.leftByte`), or the following
/// byte when that nibble is 8; the rotation is the low nibble.  Returns the
/// header values and the offset where the module/subclass remainder starts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LegacyChunkHeader {
    pub revision: u8,
    /// Legacy health is an unsigned short (the modern format uses f32).
    pub health: f32,
    pub team: u8,
    pub rotation: u8,
    /// Offset in the chunk where the module/subclass payload begins.
    pub tail_start: usize,
}

pub fn decode_legacy_chunk_header(chunk: &[u8]) -> Option<LegacyChunkHeader> {
    if chunk.len() < 4 {
        return None;
    }
    let revision = chunk[0];
    let health = u16::from_be_bytes([chunk[1], chunk[2]]) as f32;
    let packedrot = chunk[3];
    let left = (packedrot >> 4) & 0xF;
    if left == 8 {
        // Teams with id >= 8 store the full team byte after packedrot.
        if chunk.len() < 5 {
            return None;
        }
        Some(LegacyChunkHeader {
            revision,
            health,
            team: chunk[4],
            rotation: packedrot & 0xF,
            tail_start: 5,
        })
    } else {
        Some(LegacyChunkHeader {
            revision,
            health,
            team: left,
            rotation: packedrot & 0xF,
            tail_start: 4,
        })
    }
}

// ---------------------------------------------------------------------------
// MSAV WRITER (SOL-008 step 1): serializes a save in the official v11
// container format (MAX_BASELINE_SAVE_VERSION; the desktop.jar 158.1 only
// ships Save1..Save11 — v12/v13 are NOT part of this baseline; the JSON
// runtime checkpoint "version 13" is the port's private format and is
// unrelated to SaveVersion). The whole file is a zlib (deflate) stream:
// header
// "MSAV" + i32 version + regions; each region is i32 length + data.
// Region "meta" is a StringMap (writeShort count + writeUTF key/value
// pairs, Java modified UTF-8). Verified byte-for-byte against the official
// desktop.jar reader.
// ---------------------------------------------------------------------------

/// Java `DataOutput.writeUTF` (modified UTF-8): u16 byte length + bytes.
/// ASCII-only values match standard UTF-8 exactly (the official server's
/// meta values are ASCII).
fn write_utf8(out: &mut Vec<u8>, value: &str) -> std::io::Result<()> {
    let bytes = value.as_bytes();
    let len = u16::try_from(bytes.len())
        .map_err(|_| Error::new(ErrorKind::InvalidInput, "writeUTF string too long"))?;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(bytes);
    Ok(())
}

/// Official `SaveFileReader.writeStringMap`: writeShort size + UTF pairs.
fn write_string_map(out: &mut Vec<u8>, map: &HashMap<String, String>) -> std::io::Result<()> {
    out.extend_from_slice(&(map.len() as u16).to_be_bytes());
    let mut keys: Vec<&String> = map.keys().collect();
    keys.sort();
    for key in keys {
        write_utf8(out, key)?;
        write_utf8(out, &map[key])?;
    }
    Ok(())
}

/// Official `SaveIO.write` + `SaveVersion.writeRegion("meta")`:
/// zlib("MSAV" + i32 version + i32 meta_len + meta_string_map).
/// The produced bytes can be read back by `SaveIO::read_meta` and by the
/// official desktop.jar (SaveFileReader.readMeta).
pub fn write_msav_meta(map: &HashMap<String, String>, version: i32) -> std::io::Result<Vec<u8>> {
    let mut region = Vec::new();
    write_string_map(&mut region, map)?;
    let mut plain = Vec::new();
    plain.extend_from_slice(SAVE_HEADER);
    plain.extend_from_slice(&version.to_be_bytes());
    plain.extend_from_slice(&(region.len() as i32).to_be_bytes());
    plain.extend_from_slice(&region);
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    use std::io::Write;
    encoder.write_all(&plain)?;
    encoder.finish()
}

/// The order matches SaveVersion.writeContentHeader, including command
/// and stance references inside TypeIO arrays.
pub fn write_msav_content_region() -> std::io::Result<Vec<u8>> {
    Ok(canonical_content()?.to_vec())
}

/// The embedded content tables are immutable and shared by both profiles.
pub(super) fn canonical_content() -> std::io::Result<&'static [u8]> {
    static HEADER: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    if let Some(bytes) = HEADER.get() {
        return Ok(bytes);
    }
    let names = &*super::world_stream::entity_content::NAMES;
    let mut out = vec![names.iter().filter(|table| !table.is_empty()).count() as u8];
    for (kind, entries) in names
        .iter()
        .enumerate()
        .filter(|(_, table)| !table.is_empty())
    {
        out.push(kind as u8);
        out.extend_from_slice(&(entries.len() as u16).to_be_bytes());
        for name in entries {
            write_utf8(&mut out, name)?;
        }
    }
    Ok(HEADER.get_or_init(|| out))
}

/// Full save skeleton: zlib(header + version + meta region + content region
/// (+ patches region for v11+ in the official order)). The official reader
/// can parse the meta and content headers; the remaining regions
/// (map/entities/markers/custom) are still pending.
pub fn write_msav_skeleton(
    meta: &HashMap<String, String>,
    version: i32,
) -> std::io::Result<Vec<u8>> {
    let mut plain = Vec::new();
    plain.extend_from_slice(SAVE_HEADER);
    plain.extend_from_slice(&version.to_be_bytes());
    let meta_region = write_msav_meta_inner(meta, version)?;
    plain.extend_from_slice(&(meta_region.len() as i32).to_be_bytes());
    plain.extend_from_slice(&meta_region);
    // In Save12+ (official SaveVersion.write), patches precedes content.
    if version >= 12 {
        let patches = write_msav_content_patches_region(version)?;
        plain.extend_from_slice(&(patches.len() as i32).to_be_bytes());
        plain.extend_from_slice(&patches);
    }
    let content_region = canonical_content()?;
    plain.extend_from_slice(&(content_region.len() as i32).to_be_bytes());
    plain.extend_from_slice(content_region);
    // In Save11, patches followed content.
    if version == 11 {
        let patches = write_msav_content_patches_region(version)?;
        plain.extend_from_slice(&(patches.len() as i32).to_be_bytes());
        plain.extend_from_slice(&patches);
    }
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    use std::io::Write;
    encoder.write_all(&plain)?;
    encoder.finish()
}

/// The meta region payload (string map) without the outer length prefix.
fn write_msav_meta_inner(map: &HashMap<String, String>, _version: i32) -> std::io::Result<Vec<u8>> {
    let mut region = Vec::new();
    write_string_map(&mut region, map)?;
    Ok(region)
}

/// Encode terrain runs, multi-cell footprints and versioned building bodies.
pub fn write_msav_map_region(
    width: usize,
    height: usize,
    floors: &[i16],
    overlays: &[i16],
    blocks: &[i16],
    dynamic_tiles: &dashmap::DashMap<i32, crate::network::world::DynamicTile>,
    version: i32,
) -> std::io::Result<Vec<u8>> {
    write_map_for_world(
        &MsavWorld {
            width,
            height,
            floors,
            overlays,
            blocks,
            dynamic_tiles,
            team_blocks: None,
            enemy_units: &[],
            puddles: &[],
            runtime: None,
        },
        version,
    )
}

fn write_map_for_world(world: &MsavWorld<'_>, version: i32) -> std::io::Result<Vec<u8>> {
    let layers = world
        .runtime
        .map(|live| crate::network::world::TerrainEdits::capture(&live.game_state))
        .unwrap_or_default();
    terrain::encode(world, version, &terrain::tiles(world), &layers)
}

/// Build the map and its connection-time baseline from the same owned
/// tiles. The source can continue ticking while network chunks are in flight.
pub(crate) fn network_map(
    live: &crate::network::world::DynamicWorld,
) -> std::io::Result<(Vec<u8>, crate::network::world::StreamMap)> {
    use crate::network::world::{StreamMap, TerrainEdits};
    let world = MsavWorld {
        width: live.width as usize,
        height: live.height as usize,
        floors: &live.floors,
        overlays: &live.overlays,
        blocks: &live.base_blocks,
        dynamic_tiles: &live.tiles,
        runtime: Some(live),
        team_blocks: None,
        enemy_units: &[],
        puddles: &[],
    };
    let tiles = terrain::tiles(&world);
    let layers = TerrainEdits::capture(&live.game_state);
    let bytes = terrain::encode(
        &world,
        crate::compat_target::CURRENT_SAVE_VERSION,
        &tiles,
        &layers,
    )?;
    Ok((bytes, StreamMap::from_tiles(tiles, layers)))
}

fn building_save_footprint(position: i32, block: i16) -> Vec<i32> {
    let size = i32::from(crate::game::content::block_size(block)).max(1);
    let x = (position >> 16) as i16 as i32;
    let y = position as i16 as i32;
    let offset = -(size - 1) / 2;
    let mut cells = Vec::with_capacity((size * size) as usize);
    for dy in 0..size {
        for dx in 0..size {
            let px = x + offset + dx;
            let py = y + offset + dy;
            cells.push((px << 16) | (py as u16 as i32));
        }
    }
    cells
}

/// Full save with meta + content + map regions (still missing entities).
pub fn write_msav_with_map(
    meta: &HashMap<String, String>,
    version: i32,
    width: usize,
    height: usize,
    floors: &[i16],
    overlays: &[i16],
    blocks: &[i16],
) -> std::io::Result<Vec<u8>> {
    let mut plain = Vec::new();
    plain.extend_from_slice(SAVE_HEADER);
    plain.extend_from_slice(&version.to_be_bytes());
    let meta_region = write_msav_meta_inner(meta, version)?;
    plain.extend_from_slice(&(meta_region.len() as i32).to_be_bytes());
    plain.extend_from_slice(&meta_region);
    let content_region = canonical_content()?;
    plain.extend_from_slice(&(content_region.len() as i32).to_be_bytes());
    plain.extend_from_slice(content_region);
    let map_region = write_msav_map_region(
        width,
        height,
        floors,
        overlays,
        blocks,
        &dashmap::DashMap::new(),
        version,
    )?;
    plain.extend_from_slice(&(map_region.len() as i32).to_be_bytes());
    plain.extend_from_slice(&map_region);
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    use std::io::Write;
    encoder.write_all(&plain)?;
    encoder.finish()
}

/// Official `SaveVersion.writeEntities`: entity mapping (writeShort count,
/// no mods -> 0), team blocks (writeInt team count + per team: writeInt id,
/// writeInt plan count + x/y/rotation/block shorts + TypeIO config), and
/// world entities (writeInt count followed by bounded class/id/build chunks).
pub fn write_msav_entities_region(
    team_blocks: Option<&crate::engine::typeio::TeamBlocks>,
    dynamic_tiles: Option<&dashmap::DashMap<i32, crate::network::world::DynamicTile>>,
) -> std::io::Result<Vec<u8>> {
    write_msav_entities_region_with_units(team_blocks, dynamic_tiles, &[], &[], None)
}

/// Entity-region writer including live units and puddles. The public
/// two-argument wrapper above remains useful for callers that only have
/// buildings.
fn write_msav_entities_region_with_units(
    team_blocks: Option<&crate::engine::typeio::TeamBlocks>,
    _dynamic_tiles: Option<&dashmap::DashMap<i32, crate::network::world::DynamicTile>>,
    enemy_units: &[crate::network::world::EnemyUnit],
    puddles: &[(i32, f32, i16, i32)],
    runtime: Option<&crate::network::world::DynamicWorld>,
) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_be_bytes()); // entity mapping (no mods)
                                                // Team blocks (official writeTeamBlocks): only teams with plans are
                                                // serialized (TeamData.plans non-empty), mirroring the active-team list.
    let teams: Vec<&crate::engine::typeio::TeamPlans> = team_blocks
        .map(|tb| tb.teams.iter().filter(|t| !t.plans.is_empty()).collect())
        .unwrap_or_default();
    out.extend_from_slice(&(teams.len() as i32).to_be_bytes());
    for team in teams {
        out.extend_from_slice(&team.team.to_be_bytes());
        out.extend_from_slice(&(team.plans.len() as i32).to_be_bytes());
        for plan in &team.plans {
            out.extend_from_slice(&plan.x.to_be_bytes());
            out.extend_from_slice(&plan.y.to_be_bytes());
            out.extend_from_slice(&plan.rotation.to_be_bytes());
            out.extend_from_slice(&plan.block.to_be_bytes());
            crate::engine::typeio::write_object_bytes(&mut out, plan.wire_config())?;
        }
    }
    out.extend_from_slice(&write_world_entities(enemy_units, puddles, runtime)?);
    Ok(out)
}

/// SaveVersion.writeWorldEntities follows the team section. Player bodies
/// are live units in this stream and are visibility-filtered per recipient.
pub(crate) fn network_world_entities(
    world: &crate::network::world::DynamicWorld,
    team: u8,
) -> std::io::Result<Vec<u8>> {
    let units = crate::network::wire::visibility::world_units(world, team);
    let mut puddles: Vec<_> = world
        .puddles
        .puddles
        .iter()
        .map(|p| (*p.key(), p.amount, p.liquid, p.entity_id))
        .collect();
    puddles.sort_unstable_by_key(|p| p.3);
    write_world_entities(&units, &puddles, Some(world))
}

fn write_world_entities(
    enemy_units: &[crate::network::world::EnemyUnit],
    puddles: &[(i32, f32, i16, i32)],
    runtime: Option<&crate::network::world::DynamicWorld>,
) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    // SaveVersion.writeWorldEntities: only entities with serialize()==true.
    // BuildingComp is @EntityDef(serialize=false), so map buildings live
    // exclusively in the map region — never as class-6 world entities.
    let fires = runtime
        .map(|world| world.puddles.fire_snapshot())
        .unwrap_or_default();
    let weather = runtime
        .map(|w| w.game_state.extras.weather.read().entries.clone())
        .unwrap_or_default();
    let launches = runtime
        .map(|w| w.game_state.extras.launches.lock().clone())
        .unwrap_or_default();
    let units = enemy_units.iter().filter(|unit| !unit.block_unit());
    let count =
        units.clone().count() + puddles.len() + fires.len() + weather.len() + launches.len();
    if count > crate::state::MAX_WORLD_ENTITIES {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "world entity count exceeds the supported limit",
        ));
    }
    out.extend_from_slice(&(count as i32).to_be_bytes());
    // Groups.all has its own swap-removal order, including launches.
    // Collect byte ranges so sorting never moves the variable-length bodies.
    use crate::state::strategy::sync::Member;
    let mut slots =
        Vec::with_capacity(puddles.len() + fires.len() + weather.len() + launches.len());
    let mut chunks = Vec::new();
    for (position, amount, liquid, entity_id) in puddles {
        let start = chunks.len();
        chunks.extend_from_slice(&25i32.to_be_bytes());
        chunks.push(13); // Puddle
        chunks.extend_from_slice(&entity_id.to_be_bytes());
        chunks.extend_from_slice(&1i16.to_be_bytes());
        chunks.extend_from_slice(&amount.to_be_bytes());
        chunks.extend_from_slice(&liquid.to_be_bytes());
        chunks.extend_from_slice(&position.to_be_bytes());
        let (x, y) = runtime
            .and_then(|world| {
                world
                    .puddles
                    .puddles
                    .get(position)
                    .filter(|p| p.entity_id == *entity_id)
                    .map(|p| p.center)
            })
            .unwrap_or_else(|| crate::network::buildings::puddles::puddle_world_center(*position));
        chunks.extend_from_slice(&x.to_be_bytes());
        chunks.extend_from_slice(&y.to_be_bytes());
        slots.push((Member::Puddle(*entity_id), start..chunks.len()));
    }
    for (position, fire) in fires {
        use crate::network::wire::encode::{write_fire_sync, FIRE_ENTITY_CLASS_ID};
        let start = chunks.len();
        chunks.extend_from_slice(&[0; 4]);
        chunks.push(FIRE_ENTITY_CLASS_ID);
        chunks.extend_from_slice(&fire.entity_id.to_be_bytes());
        chunks.extend_from_slice(&1i16.to_be_bytes());
        write_fire_sync(&mut chunks, position, &fire)?;
        let length = (chunks.len() - start - 4) as i32;
        chunks[start..start + 4].copy_from_slice(&length.to_be_bytes());
        slots.push((Member::Fire(fire.entity_id), start..chunks.len()));
    }
    for entry in &weather {
        let start = chunks.len();
        crate::network::wire::weather::write_chunk(&mut chunks, entry)?;
        slots.push((Member::Weather(entry.entity_id), start..chunks.len()));
    }
    for flight in &launches {
        let start = chunks.len();
        super::msav_roundtrip::launch::write_chunk(&mut chunks, flight)?;
        slots.push((Member::Launch(flight.id), start..chunks.len()));
    }
    if let Some(world) = runtime {
        world.strategy.synced.order_world(&mut slots, |row| row.0);
    }
    out.reserve(chunks.len());
    for (_, range) in slots {
        out.extend_from_slice(&chunks[range]);
    }
    // Groups.unit is serialized after the non-unit entities.
    for unit in units {
        // Preserve each generated subclass. Substituting UnitEntity loses
        // tether references, payloads and timed-kill fields on rejoin.
        let class_id = unit.entity_class;
        let body = write_unit_entity_body(unit, class_id, runtime)?;
        let mut chunk = Vec::with_capacity(5 + body.len());
        chunk.push(class_id);
        chunk.extend_from_slice(&unit.id.to_be_bytes());
        chunk.extend_from_slice(&body);
        out.extend_from_slice(&(chunk.len() as i32).to_be_bytes());
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

/// Encode a complete current generated unit body. Class IDs and entity IDs
/// are written by the enclosing world entity or carried payload record.
pub(crate) fn write_unit_entity_body(
    unit: &crate::network::world::EnemyUnit,
    class_id: u8,
    runtime: Option<&crate::network::world::DynamicWorld>,
) -> std::io::Result<Vec<u8>> {
    use crate::network::codec::Writes;
    let revision = crate::network::units::controller::unit_save_revision(class_id);
    let mut out = Vec::with_capacity(120);
    out.extend_from_slice(&revision.to_be_bytes());
    crate::network::units::unit_fields::write_abilities(&mut out, unit)?;
    if matches!(class_id, 36 | 49) {
        out.write_i(crate::network::units::tether::position(runtime, unit))?;
    }
    if matches!(class_id, 4 | 17 | 19 | 32) {
        out.extend_from_slice(
            &unit
                .mech_base_rotation
                .unwrap_or(unit.rotation)
                .to_be_bytes(),
        ); // MechUnit.baseRotation
    }
    crate::network::units::controller::write_unit_controller_sync(&mut out, runtime, unit)?;
    out.extend_from_slice(&unit.elevation.to_be_bytes());
    out.extend_from_slice(&unit.flag.to_be_bytes());
    out.extend_from_slice(&unit.health.to_be_bytes());
    let core = runtime.and_then(|w| {
        w.player_sessions
            .get(&unit.id)
            .filter(|s| s.controlled_unit == crate::network::world::ControlledUnit::Core)
            .map(|s| s.value().clone())
    });
    let controller = core.clone().or_else(|| {
        runtime.and_then(|w| {
            crate::network::units::controller::controlling_session_for_unit(w, unit.id)
        })
    });
    let shooting = runtime.map_or_else(
        || {
            unit.restored_activity
                .as_ref()
                .is_some_and(|activity| activity.shooting)
        },
        |w| crate::network::wire::visibility::firing(w, unit, controller.as_ref()),
    );
    out.write_bool(shooting)?;
    let clock = (class_id == 39).then(|| unit.timed_kill());
    if let Some(clock) = clock {
        out.write_f(clock.lifetime)?;
    }
    let mine = runtime.map_or_else(
        || {
            unit.restored_activity
                .as_ref()
                .and_then(|activity| activity.mine)
        },
        |w| crate::network::units::mining::active_mine_tile(w, unit, controller.as_ref()),
    );
    out.write_i(mine.unwrap_or(-1))?;
    if let Some(held) = unit.carried_armament() {
        crate::network::wire::encode::write_mount_commands(
            &mut out,
            unit.unit_type,
            Some(held),
            (0., 0.),
            false,
        )?;
    } else {
        crate::network::wire::encode::write_unit_mounts(
            &mut out,
            runtime,
            unit.id,
            unit.unit_type,
            controller.as_ref().map_or((0., 0.), |session| {
                session
                    .weapon_aim
                    .unwrap_or((session.mouse_x, session.mouse_y))
            }),
            shooting && (controller.is_some() || unit.restored_activity.is_none()),
        )?;
    }
    if matches!(class_id, 5 | 23 | 26 | 36) {
        out.write_i(i32::try_from(unit.payloads.len()).unwrap_or(i32::MAX))?;
        for carried in &unit.payloads {
            crate::network::units::controller::write_carried_payload(&mut out, carried)?;
        }
    }
    crate::network::wire::write_unit_plans_queue(&mut out, &unit.build_plans, false)?;
    out.extend_from_slice(&unit.rotation.to_be_bytes());
    out.extend_from_slice(&unit.shield.to_be_bytes());
    out.write_bool(unit.spawned_by_core || core.is_some())?;

    let (item, amount) = crate::network::units::unit_fields::stack_record(unit);
    out.write_s(item)?;
    out.write_i(amount)?;
    crate::network::units::unit_fields::write_statuses(
        &mut out,
        &unit.statuses,
        unit.status_effect,
        unit.status_duration,
    )?;
    out.push(unit.team);
    if let Some(clock) = clock {
        out.write_f(clock.age)?;
    }
    out.extend_from_slice(&unit.unit_type.to_be_bytes());
    out.push(u8::from(unit.update_building)); // updateBuilding
    out.extend_from_slice(&unit.velocity_x.to_be_bytes());
    out.extend_from_slice(&unit.velocity_y.to_be_bytes());
    out.extend_from_slice(&unit.x.to_be_bytes());
    out.extend_from_slice(&unit.y.to_be_bytes());
    Ok(out)
}

/// Official `MapMarkers.write`: JsonIO.writeBytes of the objective markers
/// map. Empty markers serialize as `{}` (arc JsonIO of an empty IntMap).
pub fn write_msav_markers_region() -> std::io::Result<Vec<u8>> {
    Ok(b"{}".to_vec())
}

/// Official `writeCustomChunks`: writeInt(0) — no custom chunks.
pub fn write_msav_custom_region() -> std::io::Result<Vec<u8>> {
    Ok(0i32.to_be_bytes().to_vec())
}

/// Official empty `writeContentPatches` / `writeDataPatches`.
///
/// - Save11: `writeByte(0)`
/// - Save12 reader (`Save12.readDataPatches`): ignored version int + patchAmount 0 + imageAmount 0 (12 bytes)
/// - Save13 writer (`SaveVersion.writeDataPatches`): `patchFormatVersion=2` + total 0 (8 bytes)
///
/// The official 159.7 JAR never writes version 12 (`SaveIO.getVersion()` is Save13).
pub fn write_msav_content_patches_region(version: i32) -> std::io::Result<Vec<u8>> {
    match version {
        v if v >= 13 => Ok(vec![0, 0, 0, 2, 0, 0, 0, 0]),
        12 => Ok(vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        _ => Ok(vec![0]),
    }
}

/// Map layers, blueprints and live entities for `write_msav_complete`.
pub struct MsavWorld<'a> {
    pub width: usize,
    pub height: usize,
    pub floors: &'a [i16],
    pub overlays: &'a [i16],
    pub blocks: &'a [i16],
    pub team_blocks: Option<&'a crate::engine::typeio::TeamBlocks>,
    /// Built tiles (block != 0) serialized as Building entities in the map.
    pub dynamic_tiles: &'a dashmap::DashMap<i32, crate::network::world::DynamicTile>,
    /// Live hostile units serialized after buildings in the entities region.
    pub enemy_units: &'a [crate::network::world::EnemyUnit],
    /// Authoritative puddles (round 73): `(position, amount, liquid, entity_id)`.
    pub puddles: &'a [(i32, f32, i16, i32)],
    /// Live world used to emit TypeIO controllers (CommandAI/LogicAI/Player).
    pub runtime: Option<&'a crate::network::world::DynamicWorld>,
}

pub fn write_msav_complete(
    meta: &HashMap<String, String>,
    version: i32,
    world: &MsavWorld<'_>,
) -> std::io::Result<Vec<u8>> {
    let tail = world
        .runtime
        .filter(|w| !w.network_template.is_empty())
        .map(|w| super::world_stream::NativeTail::read(&w.network_template))
        .transpose()?;
    write_msav_with_tail(meta, version, world, tail)
}

pub(super) fn write_msav_with_tail(
    meta: &HashMap<String, String>,
    version: i32,
    world: &MsavWorld<'_>,
    tail: Option<super::world_stream::NativeTail>,
) -> std::io::Result<Vec<u8>> {
    let mut plain = Vec::new();
    plain.extend_from_slice(SAVE_HEADER);
    plain.extend_from_slice(&version.to_be_bytes());
    let meta_region = write_msav_meta_inner(meta, version)?;
    let content_region = write_msav_content_region()?;
    let patches_region = write_msav_content_patches_region(version)?;
    let map_region = write_map_for_world(world, version)?;
    let entities_region = write_msav_entities_region_with_units(
        world.team_blocks,
        Some(world.dynamic_tiles),
        world.enemy_units,
        world.puddles,
        world.runtime,
    )?;
    let (mut markers_region, original) = match tail {
        Some(tail) => (tail.markers, tail.custom),
        None => (write_msav_markers_region()?, write_msav_custom_region()?),
    };
    let custom_region = if let Some(runtime) = world.runtime {
        if let Some(map) = runtime.strategy.markers.read().as_ref() {
            markers_region = map.encode();
        }
        let current = crate::network::fog::capture(runtime, &runtime.wave_rules.read())?;
        super::world_stream::exploration::replace(&original, current.as_deref())?
    } else {
        original
    };
    // Official region order per version (SaveVersion.read + versions/Save*.java,
    // mirrored by world_stream::extract_msav_regions):
    //   v1-6   meta, content, map, entities
    //   v7     meta, content, map, entities, custom
    //   v8-10  meta, content, map, entities, markers, custom
    //   v11    meta, content, patches, map, entities, markers, custom
    //   v12+   meta, patches, content, map, entities, markers, custom
    let regions: Vec<Vec<u8>> = match version {
        1..=6 => vec![meta_region, content_region, map_region, entities_region],
        7 => vec![
            meta_region,
            content_region,
            map_region,
            entities_region,
            custom_region,
        ],
        8..=10 => vec![
            meta_region,
            content_region,
            map_region,
            entities_region,
            markers_region,
            custom_region,
        ],
        11 => vec![
            meta_region,
            content_region,
            patches_region,
            map_region,
            entities_region,
            markers_region,
            custom_region,
        ],
        _ => vec![
            meta_region,
            patches_region,
            content_region,
            map_region,
            entities_region,
            markers_region,
            custom_region,
        ],
    };
    for region in regions {
        plain.extend_from_slice(&(region.len() as i32).to_be_bytes());
        plain.extend_from_slice(&region);
    }
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    use std::io::Write;
    encoder.write_all(&plain)?;
    encoder.finish()
}

/// Official Building.writeBase (v11): health f32, rotation|0x80 byte, team
/// byte, version byte (3), enabled byte, moduleBitmask byte, then the present
/// modules and efficiency bytes.  `writeAll` additionally emits the
/// block-specific tail after this base.
fn write_building_base(
    out: &mut Vec<u8>,
    tile: &crate::network::world::DynamicTile,
) -> std::io::Result<()> {
    if crate::game::turrets::turret(tile.block).is_some() {
        return crate::network::buildings::snapshot::write_turret_base(
            out,
            tile,
            tile.power_stored,
        );
    }
    // Preserve injected modules and storage aliases in legacy saves.
    let block = crate::game::content::block_stats(tile.block);
    let has_items =
        block.has_items || !tile.inventory.is_empty() || matches!(tile.block, 158 | 159);
    let has_power = block.has_power || tile.power_stored > 0.0 || !tile.power_links.is_empty();
    let has_liquids =
        block.has_liquids || tile.stored_liquid >= 0 || !tile.liquid_inventory.is_empty();
    let bitmask =
        u8::from(has_items) | (u8::from(has_power) << 1) | (u8::from(has_liquids) << 2) | (1 << 3); // consume module is always present in v11
    crate::network::buildings::base::header(out, tile, bitmask)?;
    if has_items {
        let entries: Vec<(i16, i32)> = tile
            .inventory
            .iter()
            .copied()
            .filter(|(_, amount)| *amount > 0)
            .collect();
        out.extend_from_slice(
            &(u16::try_from(entries.len())
                .map_err(|_| Error::new(ErrorKind::InvalidInput, "too many item entries"))?)
            .to_be_bytes(),
        );
        for (item, amount) in entries {
            out.extend_from_slice(&item.to_be_bytes());
            out.extend_from_slice(&amount.to_be_bytes());
        }
    }
    if has_power {
        // PowerModule.write: u16 link count, packed tile positions, f32 status.
        let links = &tile.power_links;
        let count = u16::try_from(links.len())
            .map_err(|_| Error::new(ErrorKind::InvalidInput, "too many power links"))?;
        out.extend_from_slice(&count.to_be_bytes());
        for link in links {
            out.extend_from_slice(&link.to_be_bytes());
        }
        out.extend_from_slice(&tile.power_stored.to_be_bytes());
    }
    if has_liquids {
        let liquids: Vec<(i16, f32)> = if !tile.liquid_inventory.is_empty() {
            tile.liquid_inventory
                .iter()
                .copied()
                .filter(|(_, amount)| amount.is_finite() && *amount > 0.0)
                .collect()
        } else if tile.stored_liquid >= 0 && tile.liquid_amount > 0.0 {
            vec![(tile.stored_liquid, tile.liquid_amount)]
        } else {
            Vec::new()
        };
        let count = u16::try_from(liquids.len())
            .map_err(|_| Error::new(ErrorKind::InvalidInput, "too many liquid entries"))?;
        out.extend_from_slice(&count.to_be_bytes());
        for (liquid, amount) in liquids {
            out.extend_from_slice(&liquid.to_be_bytes());
            out.extend_from_slice(&amount.to_be_bytes());
        }
    }
    let efficiency = match tile.block {
        252 => (crate::network::buildings::build_tower::sample(tile) * 255.) as u8,
        393..=395 => (crate::network::economy::assembly::sample(tile) * 255.) as u8,
        382 | 383 | 389..=392 => (tile.payload_progress.clamp(0.0, 1.0) * 255.0) as u8,
        308..=316 | 320..=324 if !crate::network::buildings::base::generator_running(tile) => 0,
        _ if block.power_usage > 0. => (tile.power_stored.clamp(0., 1.) * 255.) as u8,
        _ => 255,
    };
    crate::network::buildings::base::finish(out, tile, efficiency, efficiency)
}

fn write_building_tail(
    out: &mut Vec<u8>,
    tile: &crate::network::world::DynamicTile,
    world: Option<&crate::network::world::DynamicWorld>,
) -> std::io::Result<()> {
    if let Some(stats) = crate::game::turrets::turret(tile.block) {
        return crate::network::buildings::turret::write_tail(out, tile, stats);
    }
    match tile.block {
        228 | 229 | 239 => out.push(u8::from(tile.door_open)),
        5..=20 => tile.write_site_ledger(out)?,
        244 => out.extend_from_slice(&tile.shield.to_be_bytes()),
        251 => out.extend_from_slice(&tile.production_progress.to_be_bytes()),
        384 | 385 => out.extend_from_slice(&tile.mass_driver_rotation.to_be_bytes()),
        252 => crate::network::buildings::build_tower::write(out, tile)?,
        377..=383 | 386..=396 => {
            crate::network::buildings::unit_block::write_tail(out, tile, world)?
        }
        _ => {
            if let Some(payload) = tile.payload.as_deref() {
                // PayloadBlock.write: payVector.x/y, payRotation, Payload.write.
                // Used by constructors / payload sources that inherit PayloadBlock.
                out.extend_from_slice(&0.0f32.to_be_bytes());
                out.extend_from_slice(&0.0f32.to_be_bytes());
                out.extend_from_slice(&tile.payload_rotation.to_be_bytes());
                crate::network::units::controller::write_carried_payload(out, payload)?;
            }
        }
    }
    Ok(())
}

fn apply_construct_build_tail(
    tile: &mut crate::network::world::DynamicTile,
    extra: &[u8],
    revision: u8,
    ids: &EntityContent,
) -> std::io::Result<()> {
    use crate::network::{buildings::data::BuildingData, codec::Reads};
    let invalid = || Error::new(ErrorKind::InvalidData, "invalid construction ledger");
    let mut cursor = std::io::Cursor::new(extra);
    let progress = cursor.read_f()?;
    let previous = ids.block(cursor.read_s()?)?;
    let current = ids.block(cursor.read_s()?)?;
    let count = cursor.read_b()? as i8;
    if !progress.is_finite() || count < -1 {
        return Err(invalid());
    }
    let mut rows = Vec::with_capacity(count.max(0) as usize * 3);
    for _ in 0..count {
        let fraction = cursor.read_f()?;
        let total = cursor.read_f()?;
        if !fraction.is_finite() || !total.is_finite() {
            return Err(invalid());
        }
        // The old stream has pairs of floats. Each revision 1 row
        // appends a signed integer, even when two requirements coincide.
        let left = if revision == 0 { 0 } else { cursor.read_i()? };
        rows.extend([fraction, total, left as f32]);
    }
    if cursor.position() != extra.len() as u64 {
        return Err(invalid());
    }
    tile.production_progress = progress;
    tile.stored_item = previous.max(0);
    tile.stored_amount = i32::from(current.max(0));
    tile.payload_accum = rows;
    tile.building_data = Some(Box::new(if count < 0 {
        BuildingData::UninitializedConstruction
    } else {
        BuildingData::LoadedConstruction
    }));
    Ok(())
}

fn apply_force_projector_tail(
    tile: &mut crate::network::world::DynamicTile,
    extra: &[u8],
) -> std::io::Result<()> {
    use crate::network::codec::Reads;
    let mut cursor = std::io::Cursor::new(extra);
    let broken = cursor.read_b()?;
    let buildup = cursor.read_f()?;
    let [radius, warmup, phase] = [cursor.read_f()?, cursor.read_f()?, cursor.read_f()?];
    if broken > 1
        || !buildup.is_finite()
        || [radius, warmup, phase]
            .into_iter()
            .any(|x| !(0. ..=1.).contains(&x))
        || cursor.position() != extra.len() as u64
    {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "invalid force projector state",
        ));
    }
    crate::network::combat::force::set_force_broken(tile, broken == 1);
    tile.production_progress = buildup;
    tile.transport_progress = radius;
    tile.ammo_units = warmup;
    tile.output_liquid_amount = phase;
    Ok(())
}

/// Use the live subclass codec for buildings whose sync and save bodies
/// coincide. Dedicated save codecs retain construction, injected modules,
/// production state and unit links independently of a connected client.
fn write_building_state(
    out: &mut Vec<u8>,
    tile: &crate::network::world::DynamicTile,
    world: Option<&crate::network::world::DynamicWorld>,
) -> std::io::Result<()> {
    let stats = crate::game::content::block_stats(tile.block);
    if !stats.has_building
        || matches!(tile.block,
        5..=20 | 228 | 229 | 239 | 244 | 251 | 252 |
        377..=383 | 386..=396)
        || crate::game::turrets::turret(tile.block).is_some()
        || (!stats.has_items && !tile.inventory.is_empty() && (216..=243).contains(&tile.block))
    {
        write_building_base(out, tile)?;
        write_building_tail(out, tile, world)
    } else {
        let power = std::collections::HashMap::from([(tile.position, tile.power_stored)]);
        crate::network::buildings::snapshot::encode_dynamic_tile_sync(out, tile, &power, world)
    }
}

/// Building.writeAll body (without the map's leading Building.version byte).
pub(crate) fn write_building_all_body(
    tile: &crate::network::world::DynamicTile,
) -> std::io::Result<Vec<u8>> {
    let mut body = Vec::new();
    write_building_state(&mut body, tile, None)?;
    Ok(body)
}

/// Official writeMap tile-with-build: packed 1, center boolean true, then a
/// chunk (int length) of [Building.version + Building.writeAll].
pub fn write_msav_building_chunk(
    tile: &crate::network::world::DynamicTile,
) -> std::io::Result<Vec<u8>> {
    write_msav_building_chunk_for_version(tile, 11)
}

/// Modern (SaveVersion / v10+) building chunk: i32 length prefix.
/// v4-v9 legacy readers expect a u16 prefix instead (round-73 M1).
pub fn write_msav_building_chunk_for_version(
    tile: &crate::network::world::DynamicTile,
    version: i32,
) -> std::io::Result<Vec<u8>> {
    write_building_chunk(tile, version, None)
}

fn write_building_chunk(
    tile: &crate::network::world::DynamicTile,
    version: i32,
    world: Option<&crate::network::world::DynamicWorld>,
) -> std::io::Result<Vec<u8>> {
    let mut body = vec![crate::game::content::block_stats(tile.block).revision];
    write_building_state(&mut body, tile, world)?;
    let mut chunk = Vec::new();
    if (4..=9).contains(&version) {
        // ShortChunkSaveVersion.readLegacyShortChunk = readUnsignedShort.
        let len = u16::try_from(body.len())
            .map_err(|_| Error::new(ErrorKind::InvalidData, "building chunk too large"))?;
        chunk.extend_from_slice(&len.to_be_bytes());
    } else {
        chunk.extend_from_slice(&(body.len() as i32).to_be_bytes());
    }
    chunk.extend_from_slice(&body);
    Ok(chunk)
}

/// Apply a map-region building subclass tail (`extra_data`) onto a live tile.
/// Logic processors restore their compressed program as a TypeIO byte[]
/// config; payload conveyors restore the carried payload.
pub fn apply_msav_building_tail(
    tile: &mut crate::network::world::DynamicTile,
    extra: &[u8],
) -> std::io::Result<()> {
    apply_msav_building_tail_revision(
        tile,
        extra,
        crate::game::content::block_stats(tile.block).revision,
    )
}

pub(crate) fn apply_msav_building_tail_revision(
    tile: &mut crate::network::world::DynamicTile,
    extra: &[u8],
    revision: u8,
) -> std::io::Result<()> {
    read_saved_building_tail(tile, extra, revision, &EntityContent::default())
}

pub(crate) fn read_saved_building_tail(
    tile: &mut crate::network::world::DynamicTile,
    extra: &[u8],
    revision: u8,
    ids: &EntityContent,
) -> std::io::Result<()> {
    if matches!(tile.block,325..=328|335..=338) {
        return crate::network::economy::drilling::read_tail(tile, extra, revision);
    }
    if let Some(spec) = crate::game::building::repair_station(tile.block) {
        return crate::network::economy::stations::read_tail(tile, spec, revision, extra);
    }
    if matches!(tile.block, 255 | 256) {
        return crate::network::combat::force::base::read_tail(tile, revision, extra);
    }
    if tile.block == crate::network::buildings::accelerator::BLOCK {
        return crate::network::buildings::accelerator::read(tile, extra, revision);
    }
    if extra.is_empty() && !matches!(tile.block, 5..=20 | 249 | 315 | 316 | 323 | 324) {
        return Ok(());
    }
    if let Some(stats) = crate::game::turrets::turret(tile.block) {
        use crate::network::buildings::turret;
        return turret::read_tail(tile, extra, revision, stats, ids);
    }
    if crate::game::turrets::support(tile.block).is_some() {
        return crate::network::buildings::turret::read_rotation(tile, extra);
    }
    if matches!(tile.block, 193 | 194) {
        return crate::network::economy::separation::read_tail(tile, extra, revision);
    }
    if crate::network::economy::crafting::handles(tile.block) {
        return crate::network::economy::crafting::read_tail(tile, extra);
    }
    match tile.block {
        419 => crate::network::buildings::dummy::read(tile, extra),
        257 | 258 | 260 => {
            crate::network::buildings::conveyor::read_tail(tile, extra, revision, ids)
        }
        261 => crate::network::buildings::junction::read_tail(tile, extra, revision),
        271 => crate::network::buildings::driver::read_tail(tile, extra),
        262 | 263 | 293 | 294 => {
            crate::network::buildings::bridge::read_tail(tile, extra, revision)
        }
        259 | 264 | 265 | 268..=270 | 272..=274 | 278..=280 | 282 | 412 | 414 => {
            crate::network::buildings::distribution::read_tail(tile, extra, revision, ids)
        }
        430 | 431 | 437..=442 | 445 | 446 => {
            crate::network::buildings::logic_io::read_tail(tile, extra, revision)
        }
        435 | 436 | 444 => crate::network::buildings::data::read_memory(tile, extra, revision, ids),
        432..=434 | 443 => {
            crate::network::buildings::processor::read_tail(tile, extra, revision, ids)
        }
        426 | 427 if revision >= 1 => crate::network::buildings::landing::read_launch(tile, extra),
        428 if !extra.is_empty() => {
            crate::network::buildings::landing::read(tile, extra, revision, ids)
        }
        315 | 316 | 323 | 324 => {
            crate::network::economy::generators::read_thermal(tile, extra, revision)
        }
        308..=314 | 320..=322 => {
            if extra.len() < if revision == 0 { 4 } else { 8 } {
                return Err(Error::new(
                    ErrorKind::UnexpectedEof,
                    "short generator state",
                ));
            }
            let efficiency = f32::from_be_bytes(extra[..4].try_into().unwrap());
            let time = if revision == 0 {
                0.
            } else {
                f32::from_be_bytes(extra[4..8].try_into().unwrap())
            };
            if !efficiency.is_finite() || !time.is_finite() {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "non-finite generator state",
                ));
            }
            tile.building_data = Some(Box::new(
                crate::network::buildings::data::BuildingData::Generation { efficiency, time },
            ));
            Ok(())
        }
        377..=383 | 386..=396 => {
            crate::network::buildings::unit_block::read_tail(tile, extra, ids).map(|_| ())
        }
        398..=409 | 416 | 417 => {
            let mut input = std::io::Cursor::new(extra);
            crate::network::buildings::payload::read(tile, &mut input, revision, 0, ids)?;
            if input.position() != extra.len() as u64 {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "trailing payload block data",
                ));
            }
            Ok(())
        }
        228 | 229 | 239 => {
            tile.door_open = extra[0] != 0;
            Ok(())
        }
        5..=20 => apply_construct_build_tail(tile, extra, revision, ids),
        244 => {
            if extra.len() >= 4 {
                tile.shield = f32::from_be_bytes(extra[..4].try_into().unwrap_or([0; 4]));
            }
            Ok(())
        }
        245..=248 => crate::network::buildings::projector::read_tail(tile, extra),
        249 => apply_force_projector_tail(tile, extra),
        251 if !extra.is_empty() => {
            tile.production_progress = std::io::Cursor::new(extra).read_f32::<BigEndian>()?;
            Ok(())
        }
        420 if !extra.is_empty() => {
            tile.light_color = std::io::Cursor::new(extra).read_i32::<BigEndian>()?;
            tile.config = vec![1];
            tile.config
                .extend_from_slice(&tile.light_color.to_be_bytes());
            Ok(())
        }
        418 if !extra.is_empty() => {
            let mut cursor = std::io::Cursor::new(extra);
            let progress = cursor.read_f32::<BigEndian>()?;
            let warmup = cursor.read_f32::<BigEndian>()?;
            let heat = cursor.read_f32::<BigEndian>()?;
            if !progress.is_finite() || !(0.0..=1.0).contains(&warmup) || !heat.is_finite() {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "invalid heat source state",
                ));
            }
            tile.production_progress = progress;
            tile.transport_progress = warmup;
            tile.output_liquid_amount = heat;
            tile.mass_driver_rotation = heat;
            Ok(())
        }
        252 => crate::network::buildings::build_tower::read(tile, extra, ids),
        281 => {
            if extra.len() >= 4 {
                tile.stored_amount = i32::from_be_bytes(extra[..4].try_into().unwrap_or([0; 4]));
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Payload.read / TypeIO.readPayload. All nested readers share the depth budget.
#[cfg(test)]
pub(crate) fn read_carried_payload<R: crate::network::codec::Reads + std::io::Seek>(
    input: &mut R,
) -> std::io::Result<Option<crate::network::world::CarriedPayload>> {
    read_saved_payload(input, 0, &EntityContent::default())
}

// Nested payload records have no inner length delimiter. A malformed count
// must fail the enclosing record, never shift its remaining fields.
const MAX_PAYLOAD_DEPTH: usize = 8;
/// The same count bounds network-compatible nested units and JSON saves.
pub(crate) const MAX_CARRIED_PAYLOADS: usize = 256;

pub(crate) fn read_saved_payload<R: crate::network::codec::Reads + std::io::Seek>(
    input: &mut R,
    depth: usize,
    ids: &EntityContent,
) -> std::io::Result<Option<crate::network::world::CarriedPayload>> {
    use crate::network::world::CarriedPayload;
    if !input.read_bool()? {
        return Ok(None);
    }
    if depth >= MAX_PAYLOAD_DEPTH {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "too many nested payloads",
        ));
    }
    match input.read_b()? {
        0 => {
            let class_id = input.read_b()?;
            let (mut unit, _) = read_saved_unit(input, class_id, 0, depth + 1, ids)?;
            unit.restore_passenger_descent();
            Ok(Some(CarriedPayload::Unit(unit)))
        }
        1 => Ok(Some(CarriedPayload::Build(nested::read(
            input,
            depth + 1,
            ids,
        )?))),
        _ => Err(Error::new(ErrorKind::InvalidData, "invalid payload type")),
    }
}

fn read_write_base<R: crate::network::codec::Reads>(
    input: &mut R,
    tile: &mut crate::network::world::DynamicTile,
    ids: &EntityContent,
) -> std::io::Result<()> {
    use crate::network::codec::Reads;
    tile.health = input.read_f()?;
    if !tile.health.is_finite() {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "invalid embedded building health",
        ));
    }
    let raw_rot = input.read_b()?;
    tile.rotation = raw_rot & 0x7f;
    tile.team = input.read_b()?;
    if raw_rot & 0x80 == 0 {
        return Ok(());
    }
    let version = input.read_b()?;
    if version > 4 {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "invalid embedded base revision",
        ));
    }
    if version >= 1 {
        tile.enabled = input.read_b()? == 1;
    }
    let bits = if version >= 2 { input.read_b()? } else { 0 };
    if bits & 1 != 0 {
        let count = usize::from(input.read_us()?);
        for _ in 0..count {
            let item = ids.item(input.read_s()?)?;
            let amount = input.read_i()?;
            if item >= 0 && amount > 0 {
                tile.inventory.push((item, amount));
            }
        }
    }
    if bits & 2 != 0 {
        let count = usize::from(input.read_us()?);
        for _ in 0..count {
            tile.power_links.push(input.read_i()?);
        }
        tile.power_stored = input.read_f()?;
        if !tile.power_stored.is_finite() {
            return Err(Error::new(ErrorKind::InvalidData, "invalid embedded power"));
        }
        crate::network::buildings::base::read_battery(tile, tile.power_stored);
    }
    if bits & 4 != 0 {
        let count = usize::from(input.read_us()?);
        for _ in 0..count {
            let liquid = ids.liquid(input.read_s()?)?;
            let amount = input.read_f()?;
            if liquid >= 0 && amount.is_finite() && amount > 0.0 {
                tile.liquid_inventory.push((liquid, amount));
            }
        }
        if let Some((id, amount)) =
            crate::network::buildings::base::read_current_liquid(&tile.liquid_inventory)
        {
            tile.stored_liquid = id;
            tile.liquid_amount = amount;
        }
    }
    if bits & 16 != 0 {
        tile.modifiers.time_scale = input.read_f()?;
        tile.modifiers.remaining_ticks = input.read_f()?;
        if !tile.modifiers.time_scale.is_finite() || !tile.modifiers.remaining_ticks.is_finite() {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "invalid payload modifiers",
            ));
        }
    }
    if bits & 32 != 0 {
        tile.modifiers.disabled_by = Some(input.read_i()?);
    }
    if version <= 2 {
        let _ = input.read_b()?;
    }
    if version >= 3 {
        let efficiency = [input.read_b()?, input.read_b()?];
        tile.modifiers.read_efficiency(tile.block, efficiency);
        if bits & 2 != 0 {
            // A freshly read payload has no previous consumption pass.
            tile.modifiers.carried = Some(crate::game::building::CarriedConsumption {
                power_ready: false,
                efficiency,
                released: false,
            });
        }
    }
    if version == 4 {
        tile.modifiers.visible_flags = input.read_l()? as u64;
    }
    Ok(())
}

pub(crate) struct UnitPreamble {
    revision: i16,
    ability_data: Vec<f32>,
    owner: i32,
    pub(crate) mech_base_rotation: Option<f32>,
}

/// Revision numbers are local to a generated class. For example, TankUnit
/// already writes a modern abilities array at revision 2.
pub(crate) fn read_unit_write_preamble<R: crate::network::codec::Reads>(
    input: &mut R,
    class_id: u8,
) -> std::io::Result<UnitPreamble> {
    let revision = input.read_s()?;
    let latest = crate::network::units::controller::unit_save_revision(class_id);
    if !(0..=latest).contains(&revision)
        || !crate::game::unit_types::UNIT_STATS
            .iter()
            .any(|stats| stats.entity_class == class_id)
    {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "unsupported unit class or revision",
        ));
    }
    // Revisions are local to each generated entity class. The final
    // changes (abilities added, aim fields, ammo removed) were shared.
    let age = latest - revision;
    let mut ability_data = Vec::new();
    if age <= 2 {
        let count = input.read_b()?;
        if count > 127 {
            return Err(Error::new(ErrorKind::InvalidData, "invalid ability count"));
        }
        for _ in 0..count {
            ability_data.push(input.read_f()?);
        }
    }
    if age > 0 {
        input.read_f()?; // retired ammo
    }
    if age > 3 {
        input.read_f()?; // retired armor
    }
    let owner = if matches!(class_id, 36 | 49) {
        input.read_i()?
    } else {
        -1
    };
    let mech_base_rotation = if matches!(class_id, 4 | 17 | 19 | 32) {
        let angle = input.read_f()?;
        if !angle.is_finite() {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "non-finite chassis rotation",
            ));
        }
        Some(angle)
    } else {
        None
    };
    Ok(UnitPreamble {
        revision,
        ability_data,
        owner,
        mech_base_rotation,
    })
}

#[cfg(test)]
pub(crate) fn read_unit_write<R: crate::network::codec::Reads + std::io::Seek>(
    input: &mut R,
    class_id: u8,
) -> std::io::Result<crate::network::world::EnemyUnit> {
    read_saved_unit(input, class_id, 0, 0, &EntityContent::default()).map(|(body, _)| body)
}

/// Keep the controller from the original read. The top-level entity
/// installs it after registration. A passenger owns its stored order.
pub(crate) fn read_saved_unit<R: crate::network::codec::Reads + std::io::Seek>(
    input: &mut R,
    class_id: u8,
    unit_id: i32,
    depth: usize,
    ids: &EntityContent,
) -> std::io::Result<(
    crate::network::world::EnemyUnit,
    crate::network::units::controller::ControllerSnapshot,
)> {
    use crate::network::units::controller::read_saved_controller;
    use crate::network::world::EnemyUnit;

    let UnitPreamble {
        revision,
        ability_data,
        owner,
        mech_base_rotation,
    } = read_unit_write_preamble(input, class_id)?;
    let mut controller = read_saved_controller(input, unit_id, ids)?;
    let latest = crate::network::units::controller::unit_save_revision(class_id);
    let age = latest - revision;
    // The oldest oct had no deactivated flag and gained flag/mineTile
    // one revision earlier than the other payload carriers.
    let oct = class_id == 26;
    if revision == 0 && latest >= 7 && !oct {
        input.read_bool()?;
    }
    let elevation = input.read_f()?;
    let flag = if latest < 7 || revision >= if oct { 1 } else { 2 } {
        input.read_d()?
    } else {
        0.
    };
    let health = input.read_f()?;
    let shooting = input.read_bool()?;
    let lifetime = if class_id == 39 { input.read_f()? } else { 0.0 };
    let mine_from = match class_id {
        2 | 3 | 4 | 20 | 21 | 23 | 24 => 3,
        26 => 2,
        _ => 0,
    };
    let mine = if revision >= mine_from {
        let pos = input.read_i()?;
        (pos != -1).then_some(pos)
    } else {
        None
    };
    let mounts = input.read_b()? as usize;
    for _ in 0..mounts {
        let _ = input.read_b()?;
        let _ = input.read_f()?;
        let _ = input.read_f()?;
    }
    let mut payloads = Vec::new();
    if matches!(class_id, 5 | 23 | 26 | 36) {
        let count = input.read_i()?;
        if count < 0 || count as usize > MAX_CARRIED_PAYLOADS {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "invalid carried payload count",
            ));
        }
        for _ in 0..count {
            let payload = read_saved_payload(input, depth, ids)?
                .ok_or_else(|| Error::new(ErrorKind::InvalidData, "empty unit payload"))?;
            payloads.push(payload);
        }
    }
    let plans_from = match class_id {
        2 | 3 | 4 | 20 | 24 => 4,
        16 => 3,
        _ => 0,
    };
    let plan_count = if revision >= plans_from {
        input.read_i()?
    } else {
        0
    };
    if !(0..=65_536).contains(&plan_count) {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "invalid build plan count",
        ));
    }
    let mut build_plans = Vec::new();
    for _ in 0..plan_count {
        let breaking = input.read_bool()?;
        let position = input.read_i()?;
        let (block, rotation, config) = if breaking {
            (0i16, 0u8, vec![0])
        } else {
            let block = ids.block(input.read_s()?)?;
            if !crate::game::content::valid_content_id(1, block) {
                return Err(Error::new(ErrorKind::InvalidData, "invalid plan block"));
            }
            let rotation = crate::game::content::plan_rotation_for_version(
                block,
                input.read_b()?,
                ids.profile,
            );
            let has_config = input.read_b()? == 1;
            let config = super::typeio::read_saved_object(input, ids)?;
            (block, rotation, if has_config { config } else { vec![0] })
        };
        build_plans.push(crate::network::world::UnitBuildPlan {
            breaking,
            position,
            block,
            rotation,
            config,
        });
    }
    let rotation = input.read_f()?;
    let shield = input.read_f()?;
    let spawned_by_core = input.read_bool()?;
    let item = ids.item(input.read_s()?)?;
    let amount = input.read_i()?;
    let statuses =
        crate::network::units::unit_fields::read_mapped_statuses(input, |id| ids.status(id))?;
    let team = input.read_b()?;
    let missile_clock = if class_id == 39 {
        let age = input.read_f()?;
        if !lifetime.is_finite() || lifetime < 0.0 || !age.is_finite() {
            return Err(Error::new(ErrorKind::InvalidData, "invalid timed unit age"));
        }
        Some(crate::network::units::timed::MissileClock::new(
            lifetime,
            age.clamp(0.0, lifetime),
        ))
    } else {
        None
    };
    let unit_type = ids.unit(input.read_s()?)?;
    if statuses.iter().any(|s| {
        s.dynamic
            .as_ref()
            .is_some_and(|d| d.stationary_speed.is_some())
    }) && !crate::game::unit_types::unit_stats(unit_type)
        .is_some_and(|s| s.speed == 0. && s.entity_class == class_id)
    {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "non-finite speed for mobile unit",
        ));
    }
    let update_building = if age <= 4 { input.read_bool()? } else { true };
    let (velocity_x, velocity_y) = if age <= 3 {
        (input.read_f()?, input.read_f()?)
    } else {
        (0.0, 0.0)
    };
    let x = input.read_f()?;
    let y = input.read_f()?;

    let spec = crate::network::units::enemy_spec(unit_type)
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "unknown saved unit type"))?;
    if [
        x, y, rotation, velocity_x, velocity_y, elevation, health, shield,
    ]
    .iter()
    .any(|v| !v.is_finite())
        || !flag.is_finite()
        || ability_data.iter().any(|v| !v.is_finite())
    {
        return Err(Error::new(ErrorKind::InvalidData, "non-finite unit state"));
    }
    let body = EnemyUnit {
        id: unit_id,
        unit_type,
        entity_class: class_id,
        team,
        x,
        y,
        rotation,
        health,
        shield,
        status_effect: statuses.first().map(|s| s.effect).unwrap_or(-1),
        status_duration: statuses.first().map(|s| s.time).unwrap_or(f32::MAX),
        statuses,
        velocity_x,
        velocity_y,
        elevation,
        payloads,
        flag,
        items: if item >= 0 && (amount > 0 || (amount == 0 && item > 0)) {
            vec![(item, amount)]
        } else {
            Vec::new()
        },
        restored_activity: crate::network::units::activity::Activity::cold(shooting, mine),
        mine_progress: 0.0,
        attack_reload: 0.0,
        secondary_attack_reload: 0.0,
        tertiary_attack_reload: 0.0,
        quaternary_attack_reload: 0.0,
        move_speed: spec.speed,
        attack_damage: spec.attack_damage,
        attack_reload_time: spec.attack_reload,
        attack_range: spec.attack_range,
        authority: controller.authority,
        build_plans,
        update_building,
        missile_retarget: 0.0,
        missile_target: None,
        missile_shooter: None,
        missile_intent: None,
        navanax_emp_reload: [0.0; 2],
        navanax_emp_side: [false; 2],
        navanax_lasers: Default::default(),
        missile_source_position: None,
        missile_source_generation: None,
        spawned_by_core,
        missile_clock,
        missile_time: missile_clock.map_or(0.0, |c| c.remaining()),
        status_agg: None,
        mech_base_rotation,
        tether: crate::network::units::tether::Binding::read(owner, item),
        ability_runtime: None,
        ability_data,
        drown_progress: 0.0,
        stored_order: if depth > 0 {
            // The modern controller reader resolves null and unknown
            // command IDs to move, including recursively carried units.
            // Legacy tag 4 has no command field.
            controller
                .order
                .take()
                .filter(|order| {
                    matches!(controller.tag, 6..=9)
                        || order.target_x.is_some()
                        || order.target_kind != 0
                        || order.stances != 0
                        || !order.queue.is_empty()
                })
                .map(Box::new)
        } else {
            None
        },
    };
    Ok((body, controller))
}

// ---------------------------------------------------------------------------
// CONTENT IDENTITY (SOL-008): a stable SHA-256 over the exact serialized
// content header + map region bytes.  Both writers are deterministic for a
// given world, so the digest identifies the map/content of a save
// independently of its meta tags or save slot.  The digest is implemented
// dependency-free (FIPS 180-4) because the crate has no crypto dependency.
// ---------------------------------------------------------------------------

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// Minimal dependency-free SHA-256 (FIPS 180-4) with an incremental API.
/// Used only for stable content identity; not a constant-time primitive.
struct Sha256 {
    state: [u32; 8],
    buffer: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Sha256 {
    fn new() -> Self {
        Sha256 {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buffer: [0; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let need = 64 - self.buf_len;
            let take = need.min(data.len());
            self.buffer[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buffer;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buffer[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for (i, k) in SHA256_K.iter().enumerate() {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(*k)
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }

    fn finish(mut self) -> [u8; 32] {
        let bit_len = self.total_len.wrapping_mul(8);
        self.update(&[0x80]);
        while self.buf_len != 56 {
            self.update(&[0]);
        }
        self.buffer[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buffer;
        self.compress(&block);
        let mut out = [0u8; 32];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

fn sha256_hex(digest: &[u8; 32]) -> String {
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Stable content identity of a save: SHA-256 over the exact serialized
/// content header + map region (the bytes `write_msav_content_region` and
/// `write_msav_map_region` emit).  Deterministic for a given world; used by
/// `listener.rs` (via `write_msav_complete`) to fingerprint saved maps.
pub fn msav_content_hash(world: &MsavWorld<'_>) -> std::io::Result<[u8; 32]> {
    let mut hasher = Sha256::new();
    hasher.update(canonical_content()?);
    hasher.update(&write_map_for_world(world, 11)?);
    Ok(hasher.finish())
}

/// Hex form of [`msav_content_hash`].
pub fn msav_content_hash_hex(world: &MsavWorld<'_>) -> std::io::Result<String> {
    Ok(sha256_hex(&msav_content_hash(world)?))
}

#[cfg(test)]
pub(super) mod tests;
