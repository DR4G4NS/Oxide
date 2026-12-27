#![allow(dead_code)]

mod nested;

use byteorder::{BigEndian, ReadBytesExt};
use flate2::read::ZlibDecoder;
use std::collections::HashMap;
use std::io::{Error, ErrorKind, Read};

pub const SAVE_HEADER: &[u8; 4] = b"MSAV";

/// Highest MSAV SaveVersion the current target accepts (Save1..Save13).
pub const MAX_BASELINE_SAVE_VERSION: i32 = crate::compat_target::CURRENT_SAVE_VERSION;
const MAX_REGION_SIZE: usize = 64 * 1024 * 1024;
const MAX_MAP_TILES: usize = 4_000_000;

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
            13.. => patches == [0, 0, 0, 2, 0, 0, 0, 0],
            _ => true,
        };
        if vanilla_empty {
            Ok(())
        } else {
            Err(Error::new(
                ErrorKind::Unsupported,
                "maps with data patches or external assets are outside the certified vanilla 159.7 host scope",
            ))
        }
    }

    fn read_patches_region<R: Read>(reader: &mut R, version: i32) -> Result<(), Error> {
        let len = Self::checked_length(reader.read_i32::<BigEndian>()?, "patches")?;
        let mut data = vec![0u8; len];
        reader.read_exact(&mut data)?;
        Self::validate_patches_region(version, &data)
    }

    fn skip_region<R: Read>(reader: &mut R) -> std::io::Result<()> {
        let len = Self::checked_length(reader.read_i32::<BigEndian>()?, "region")?;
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

    pub fn read_meta<R: Read>(reader: R) -> Result<SaveMeta, Error> {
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
        let map = Self::read_string_map(&mut zlib)?;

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
        if version <= 10 {
            Self::skip_region(&mut zlib)?;
        } else if version == 11 {
            Self::skip_region(&mut zlib)?;
            Self::read_patches_region(&mut zlib, version)?;
        } else {
            Self::read_patches_region(&mut zlib, version)?;
            Self::skip_region(&mut zlib)?;
        }

        // 3. Map region (format depends on the save version)
        let (_width, _height, tiles) = Self::read_map_region(&mut zlib, version)?;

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
    ) -> Result<(u16, u16, Vec<Tile>), Error> {
        let _map_len = zlib.read_i32::<BigEndian>()?;
        let width = zlib.read_u16::<BigEndian>()?;
        let height = zlib.read_u16::<BigEndian>()?;
        let total = checked_map_area(width.into(), height.into())?;
        let mut tiles = vec![Tile::default(); total];

        Self::read_map_floors(zlib, total, &mut tiles)?;

        match version {
            1..=3 => Self::read_map_blocks_legacy(zlib, total, &mut tiles)?,
            // Save4..Save9 use ShortChunkSaveVersion (u16 chunks); Save10
            // extends SaveVersion (i32 chunks) — round-73 M1 dispatch fix.
            4..=9 => Self::read_map_blocks_short(zlib, total, &mut tiles)?,
            _ => Self::read_map_blocks_modern(zlib, total, &mut tiles)?,
        }
        Ok((width, height, tiles))
    }

    /// 4.a Floor and overlay with consecutive-run compression (identical in
    /// every save version).  // SOL-008 REMAINING: the official reader maps
    /// a floor id resolving to `Blocks.air` to `stone` on v1-v10 saves; the
    /// port has no content registry at this layer and preserves the raw id
    /// (byte-exact round trip instead).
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
    ) -> std::io::Result<()> {
        let mut i = 0;
        while i < total {
            let block_id = zlib.read_i16::<BigEndian>()?;
            tiles[i].block_id = block_id;

            if block_has_building(block_id) {
                let chunk_len = zlib.read_u16::<BigEndian>()? as usize;
                let mut chunk_data = vec![0u8; chunk_len];
                zlib.read_exact(&mut chunk_data)?;
                tiles[i].has_entity = true;
                tiles[i].entity_data = chunk_data;
            } else {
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
}

/// Whether a block carries a Building entity (`Block.hasBuilding()` in the
/// official reader).  The port approximates it with the official `synthetic`
/// flag of the v158.1 registry — in the official content every synthetic
/// block has a build type and every non-synthetic vanilla block (walls,
/// floors, ores, decorations) has none.
/// // SOL-008 REMAINING: editor-only blocks that set an explicit buildType
/// without being synthetic are not covered by this approximation.
fn block_has_building(block_id: i16) -> bool {
    crate::game::content::block_pathing(block_id).synthetic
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

/// Result of parsing a v1-v3 MSAV save.  The map region is fully decoded;
/// legacy building chunks and world entities are preserved as opaque bytes
/// (their subclass payloads are not modeled by the port), and every
/// preserved-but-unsupported payload is listed in `warnings`.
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
    /// Reads a v1-v3 (legacy) MSAV save end to end: meta region, map region
    /// (legacy block format) and a best-effort entities region.  Building
    /// chunk payloads and world entities are preserved raw — the port does
    /// not decode their block-specific modules or subclass tails.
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

        // 2. Content region: the temporary content mapper of the official
        // reader is irrelevant to the port (block ids are kept raw), so the
        // region is skipped.
        Self::skip_region(&mut zlib)?;

        // 3. Map region.
        let (width, height, tiles) = Self::read_map_region(&mut zlib, version)?;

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
                "unsupported legacy entity data: {skipped} world-entity chunks in {groups} group(s) preserved raw"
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
        for _ in 0..team_count {
            let team = reader.read_i32::<BigEndian>()?;
            let plan_count = reader.read_i32::<BigEndian>()?;
            if !(0..=1000).contains(&plan_count) {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "invalid legacy team plan count",
                ));
            }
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

    /// `readLegacyEntities` (Save1/Save2/Save3): u8 group count, per group an
    /// i32 amount and that many u16-prefixed entity chunks, which are skipped
    /// (their subclass payloads are not modeled).  Returns (groups, skipped).
    fn read_legacy_entity_groups<R: Read>(reader: &mut R) -> Result<(u8, usize), Error> {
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
                let mut chunk = vec![0u8; chunk_len];
                reader.read_exact(&mut chunk)?;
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

/// Official `SaveVersion.writeContentHeader`: the content region maps every
/// mappable content type to its official names in id order. The port writes
/// the four types it fully registers (items, blocks, liquids, units) with
/// the exact v158.1 names from the jar-derived tables, so the official
/// reader maps the save's content ids identically.
pub fn write_msav_content_region() -> std::io::Result<Vec<u8>> {
    use crate::game::block_names::block_name_from_id;
    use crate::logic::{item_name_from_id, liquid_name_from_id, unit_name_from_id};
    let mut out = Vec::new();
    // writeByte(mappable) = 4 types.
    out.push(4);
    // items (ContentType.item ordinal 0), 22 entries.
    out.push(0);
    out.extend_from_slice(&22u16.to_be_bytes());
    for id in 0..22 {
        write_utf8(&mut out, item_name_from_id(id).unwrap_or_default())?;
    }
    // blocks (ContentType.block ordinal 1), 447 entries.
    out.push(1);
    out.extend_from_slice(&447u16.to_be_bytes());
    for id in 0..447 {
        write_utf8(&mut out, block_name_from_id(id).unwrap_or_default())?;
    }
    // liquids (ContentType.liquid ordinal 4), 11 entries.
    out.push(4);
    out.extend_from_slice(&11u16.to_be_bytes());
    for id in 0..11 {
        write_utf8(&mut out, liquid_name_from_id(id).unwrap_or_default())?;
    }
    // units (ContentType.unit ordinal 6), 69 entries (desktop 158.1 jar
    // dump: Vars.content.units() size). The port previously wrote 60 with
    // empty names for the ids its old table did not cover, which the
    // official reader cannot map; the unified registry fixes the names.
    out.push(6);
    out.extend_from_slice(&(crate::game::unit_types::UNIT_COUNT as u16).to_be_bytes());
    for id in 0..crate::game::unit_types::UNIT_COUNT as i16 {
        write_utf8(&mut out, unit_name_from_id(id).unwrap_or_default())?;
    }
    Ok(out)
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
    let content_region = write_msav_content_region()?;
    plain.extend_from_slice(&(content_region.len() as i32).to_be_bytes());
    plain.extend_from_slice(&content_region);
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

/// Official `SaveVersion.writeMap`: width/height shorts, floor+overlay RLE
/// (writeShort floor, writeShort overlay, writeByte run-1), then blocks
/// (writeShort block id, writeByte packed, optional savedata bytes). The
/// port serializes the base map without building entities (packed 0); the
/// official reader reconstructs the terrain.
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
    let (width, height) = (world.width, world.height);
    let (floors, overlays, blocks) = (world.floors, world.overlays, world.blocks);
    let dynamic_tiles = world.dynamic_tiles;
    let total = checked_map_area(width, height)?;
    let mut out = Vec::new();
    out.extend_from_slice(&(width as u16).to_be_bytes());
    out.extend_from_slice(&(height as u16).to_be_bytes());
    // floors + overlays with consecutive-run compression.
    let mut i = 0usize;
    while i < total {
        let floor = floors.get(i).copied().unwrap_or(0);
        let overlay = overlays.get(i).copied().unwrap_or(0);
        let mut consecutives = 0usize;
        while i + 1 + consecutives < total && consecutives < 255 {
            let nf = floors.get(i + 1 + consecutives).copied().unwrap_or(0);
            let no = overlays.get(i + 1 + consecutives).copied().unwrap_or(0);
            if nf != floor || no != overlay {
                break;
            }
            consecutives += 1;
        }
        out.extend_from_slice(&(floor as u16).to_be_bytes());
        out.extend_from_slice(&(overlay as u16).to_be_bytes());
        out.push(consecutives as u8);
        i += 1 + consecutives;
    }
    // Blocks with run compression; built tiles carry their Building entity.
    // Multiblock footprints must match SaveVersion.writeMap: only the center
    // writes a building chunk; occupied non-center cells still carry
    // hadEntity + isCenter=false so a later air run cannot `setBlock(air)`
    // over the footprint (desktop.jar 158.1 endMapLoad NPEs on null tiles).
    let occupancy = map_building_occupancy(dynamic_tiles);
    let mut i = 0usize;
    while i < total {
        let x = i as i32 % width as i32;
        let y = i as i32 / width as i32;
        let pos = (x << 16) | y;
        if let Some(cell) = occupancy.get(&pos) {
            out.extend_from_slice(&(cell.block as u16).to_be_bytes());
            out.push(1); // hadEntity
            out.push(u8::from(cell.is_center));
            if cell.is_center {
                let chunk = write_building_chunk(&cell.tile, version, world.runtime)?;
                out.extend_from_slice(&chunk);
            }
            i += 1;
            continue;
        }
        let block = blocks.get(i).copied().unwrap_or(0);
        out.extend_from_slice(&(block as u16).to_be_bytes());
        out.push(0); // packed: no build, no savedata
        let mut consecutives = 0usize;
        while i + 1 + consecutives < total && consecutives < 255 {
            let next = i + 1 + consecutives;
            let nx = next as i32 % width as i32;
            let ny = next as i32 / width as i32;
            let npos = (nx << 16) | ny;
            if occupancy.contains_key(&npos) {
                break;
            }
            if blocks.get(next).copied().unwrap_or(0) != block {
                break;
            }
            consecutives += 1;
        }
        out.push(consecutives as u8);
        i += 1 + consecutives;
    }
    Ok(out)
}

struct MapOccupancyCell {
    is_center: bool,
    block: i16,
    tile: crate::network::world::DynamicTile,
}

fn map_building_occupancy(
    dynamic_tiles: &dashmap::DashMap<i32, crate::network::world::DynamicTile>,
) -> HashMap<i32, MapOccupancyCell> {
    let mut occupancy = HashMap::new();
    for entry in dynamic_tiles.iter() {
        let tile = entry.value();
        if tile.block == 0 {
            continue;
        }
        for cell in building_save_footprint(tile.position, tile.block) {
            let is_center = cell == tile.position;
            if is_center {
                occupancy.insert(
                    cell,
                    MapOccupancyCell {
                        is_center: true,
                        block: tile.block,
                        tile: tile.clone(),
                    },
                );
            } else {
                occupancy.entry(cell).or_insert(MapOccupancyCell {
                    is_center: false,
                    block: tile.block,
                    tile: tile.clone(),
                });
            }
        }
    }
    occupancy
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
    let content_region = write_msav_content_region()?;
    plain.extend_from_slice(&(content_region.len() as i32).to_be_bytes());
    plain.extend_from_slice(&content_region);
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
            crate::engine::typeio::write_object_bytes(&mut out, &plan.config)?;
        }
    }
    // SaveVersion.writeWorldEntities: only entities with serialize()==true.
    // BuildingComp is @EntityDef(serialize=false), so map buildings live
    // exclusively in the map region — never as class-6 world entities.
    let fires = runtime
        .map(|world| world.puddles.fire_snapshot())
        .unwrap_or_default();
    out.extend_from_slice(
        &((enemy_units.len() + puddles.len() + fires.len()) as i32).to_be_bytes(),
    );
    for unit in enemy_units {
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
    // Puddles (round 73 A2): `SaveVersion.writeWorldEntities` includes every
    // entity with `serialize()==true`, and `Puddle.serialize()` returns true.
    // Chunk = [b classId 13][i entity id][Puddle.write] with
    // `Puddle.write(Writes)` = s 1 (rev), f amount, s liquid.id, i tile.pos
    // (TypeIO.writeTile), f x, f y — all verified in the desktop.jar 158.1
    // bytecode. x/y are the tile center world coordinates.
    for (position, amount, liquid, entity_id) in puddles {
        let mut chunk = Vec::with_capacity(24);
        chunk.push(13); // mindustry.gen.Puddle.classId()
        chunk.extend_from_slice(&entity_id.to_be_bytes());
        chunk.extend_from_slice(&1i16.to_be_bytes()); // Puddle.write revision
        chunk.extend_from_slice(&amount.to_be_bytes());
        chunk.extend_from_slice(&liquid.to_be_bytes());
        chunk.extend_from_slice(&position.to_be_bytes());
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
        chunk.extend_from_slice(&x.to_be_bytes());
        chunk.extend_from_slice(&y.to_be_bytes());
        out.extend_from_slice(&(chunk.len() as i32).to_be_bytes());
        out.extend_from_slice(&chunk);
    }
    for (position, fire) in fires {
        use crate::network::wire::encode::{write_fire_sync, FIRE_ENTITY_CLASS_ID};
        let mut chunk = Vec::with_capacity(27);
        chunk.push(FIRE_ENTITY_CLASS_ID);
        chunk.extend_from_slice(&fire.entity_id.to_be_bytes());
        chunk.extend_from_slice(&1i16.to_be_bytes());
        write_fire_sync(&mut chunk, position, &fire)?;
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
        out.write_i(runtime.map_or(-1, |world| world.drone_building(unit.id)))?;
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
    out.push(0); // isShooting
    let lifetime = crate::game::unit_types::unit_missile_lifetime(unit.unit_type).unwrap_or(102.0);
    if class_id == 39 {
        out.write_f(lifetime)?;
    }
    out.extend_from_slice(&(-1i32).to_be_bytes()); // mineTile: null
                                                   // Detached units have no live weapon commands. A map save retains
                                                   // the same per-mount flags and aim as a network snapshot.
    crate::network::wire::encode::write_unit_mounts(
        &mut out,
        runtime,
        unit.id,
        unit.unit_type,
        (0., 0.),
        false,
    )?;
    if matches!(class_id, 5 | 23 | 26 | 36) {
        out.write_i(i32::try_from(unit.payloads.len()).unwrap_or(i32::MAX))?;
        for carried in &unit.payloads {
            crate::network::units::controller::write_carried_payload(&mut out, carried)?;
        }
    }
    crate::network::wire::write_unit_plans_queue(&mut out, &unit.build_plans, false)?;
    out.extend_from_slice(&unit.rotation.to_be_bytes());
    out.extend_from_slice(&unit.shield.to_be_bytes());
    out.push(0); // spawnedByCore

    let (item, amount) = crate::network::units::unit_fields::unit_stack(unit).unwrap_or((0, 0));
    out.write_s(item)?;
    out.write_i(amount)?;
    crate::network::units::unit_fields::write_statuses(
        &mut out,
        &unit.statuses,
        unit.status_effect,
        unit.status_duration,
    )?;
    out.push(unit.team);
    if class_id == 39 {
        out.write_f(crate::network::units::controller::missile_age(
            unit, lifetime,
        ))?;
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
    write_msav_markers_region_json("{}")
}

pub fn write_msav_markers_region_json(json: &str) -> std::io::Result<Vec<u8>> {
    let body = if json.trim().is_empty() { "{}" } else { json };
    Ok(body.as_bytes().to_vec())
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

/// Complete v11-v13 save with every official region: meta, content, patches,
/// map, entities, markers, custom. The official reader can load this save
/// (SaveIO.load): the world is reconstructed with the map terrain and no
/// live entities or buildings.
/// World data for `write_msav_complete`.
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
    let markers_region = write_msav_markers_region_json(
        &world
            .runtime
            .map(|runtime| runtime.game_state.extras.markers_json.read().clone())
            .unwrap_or_else(|| "{}".into()),
    )?;
    let custom_region = if let Some(runtime) = world.runtime {
        let current = crate::network::fog::capture(runtime, &runtime.wave_rules.read())?;
        let original = if runtime.network_template.is_empty() {
            write_msav_custom_region()?
        } else {
            crate::engine::world_stream::inspect_custom_chunks(&runtime.network_template)?
        };
        crate::engine::world_stream::exploration::replace(&original, current.as_deref())?
    } else {
        write_msav_custom_region()?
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
    // PowerGenerator.GeneratorBuild.write(): productionEfficiency and
    // generateTime. ConsumeGenerator (combustion/thermal/steam/etc.) and
    // SolarGenerator inherit this exact tail. DynamicTile does not track
    // these animation values, so the official defaults (zero) are valid.
    let generator = matches!(tile.block, 308..=316 | 320..=323);
    if generator {
        let production_efficiency = if tile.block == 315 {
            (tile
                .inventory
                .iter()
                .find(|(item, _)| *item == 7)
                .map(|(_, amount)| *amount)
                .unwrap_or(0) as f32
                / 30.0)
                .clamp(0.0, 1.0)
        } else if tile.block == 316 {
            tile.output_liquid_amount.clamp(0.0, 1.0).powi(5)
        } else {
            0.0
        };
        let (eff, time) = crate::network::buildings::base::generator_state(tile)
            .unwrap_or((production_efficiency, 0.));
        out.extend_from_slice(&eff.to_be_bytes());
        out.extend_from_slice(&time.to_be_bytes());
    }
    // Nuclear/impact reactors append one value to GeneratorBuild; the
    // variable reactor appends three values (heat, instability, warmup).
    match tile.block {
        200 | 201 => {
            // GenericCrafterBuild writes normalized progress and warmup;
            // HeatCrafter inherits the same two-float tail.
            let time = crate::network::buildings::snapshot::generic_crafter_time(tile.block)
                .unwrap_or(1.0);
            out.extend_from_slice(&(tile.production_progress / time).to_be_bytes());
            out.extend_from_slice(&0.0f32.to_be_bytes());
        }
        315 | 316 => out.extend_from_slice(&tile.output_liquid_amount.max(0.0).to_be_bytes()),
        323 => {
            out.extend_from_slice(&0.0f32.to_be_bytes());
            out.extend_from_slice(&0.0f32.to_be_bytes());
            out.extend_from_slice(&0.0f32.to_be_bytes());
        }
        228 | 229 | 239 => out.push(u8::from(tile.door_open)),
        5..=20 => write_construct_build_tail(out, tile)?,
        244 => out.extend_from_slice(&tile.shield.to_be_bytes()),
        249 => write_force_projector_tail(out, tile)?,
        251 => out.extend_from_slice(&tile.production_progress.to_be_bytes()),
        384 | 385 => out.extend_from_slice(&tile.mass_driver_rotation.to_be_bytes()),
        252 => write_build_tower_tail(out, tile)?,
        281 => out.extend_from_slice(&tile.stored_amount.to_be_bytes()),
        282 => {
            out.extend_from_slice(
                &crate::network::buildings::distribution::cargo_filter(tile).to_be_bytes(),
            );
            out.push(u8::from(tile.ammo_units > 0.5));
        }
        335 | 336 => {
            out.extend_from_slice(&tile.transport_progress.to_be_bytes());
            out.extend_from_slice(&tile.production_progress.to_be_bytes());
        }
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

fn write_construct_build_tail(
    out: &mut Vec<u8>,
    tile: &crate::network::world::DynamicTile,
) -> std::io::Result<()> {
    use crate::network::codec::Writes;
    out.write_f(tile.production_progress)?;
    out.write_s(tile.stored_item)?;
    out.write_s(i16::try_from(tile.stored_amount).unwrap_or(0))?;
    if tile.payload_accum.is_empty() {
        out.write_b(-1i8 as u8)?;
    } else {
        let count = (tile.payload_accum.len() / 3).min(127);
        out.write_b(count as u8)?;
        for chunk in tile.payload_accum.chunks(3).take(count) {
            out.write_f(chunk.first().copied().unwrap_or(0.0))?;
            out.write_f(chunk.get(1).copied().unwrap_or(0.0))?;
            out.write_i(chunk.get(2).copied().unwrap_or(0.0) as i32)?;
        }
    }
    Ok(())
}

fn apply_construct_build_tail(
    tile: &mut crate::network::world::DynamicTile,
    extra: &[u8],
) -> std::io::Result<()> {
    use crate::network::codec::Reads;
    let mut cursor = std::io::Cursor::new(extra);
    tile.production_progress = cursor.read_f().unwrap_or(0.0);
    tile.stored_item = cursor.read_s().unwrap_or(-1);
    tile.stored_amount = i32::from(cursor.read_s().unwrap_or(0));
    let count = cursor.read_b().unwrap_or(0xFF) as i8;
    tile.payload_accum.clear();
    if count >= 0 {
        for _ in 0..count {
            tile.payload_accum.push(cursor.read_f().unwrap_or(0.0));
            tile.payload_accum.push(cursor.read_f().unwrap_or(0.0));
            tile.payload_accum.push(cursor.read_i().unwrap_or(0) as f32);
        }
    }
    Ok(())
}

fn write_force_projector_tail(
    out: &mut Vec<u8>,
    tile: &crate::network::world::DynamicTile,
) -> std::io::Result<()> {
    use crate::network::codec::Writes;
    out.write_bool(crate::network::economy::force_broken(tile))?;
    out.write_f(tile.production_progress)?;
    out.write_f(tile.transport_progress)?;
    out.write_f(tile.ammo_units)?;
    out.write_f(tile.output_liquid_amount)?;
    Ok(())
}

fn apply_force_projector_tail(
    tile: &mut crate::network::world::DynamicTile,
    extra: &[u8],
) -> std::io::Result<()> {
    use crate::network::codec::Reads;
    let mut cursor = std::io::Cursor::new(extra);
    let broken = cursor.read_bool().unwrap_or(false);
    crate::network::economy::set_force_broken(tile, broken);
    tile.production_progress = cursor.read_f().unwrap_or(0.0);
    tile.transport_progress = cursor.read_f().unwrap_or(0.0);
    tile.ammo_units = cursor.read_f().unwrap_or(0.0);
    tile.output_liquid_amount = cursor.read_f().unwrap_or(0.0);
    Ok(())
}

fn write_build_tower_tail(
    out: &mut Vec<u8>,
    tile: &crate::network::world::DynamicTile,
) -> std::io::Result<()> {
    use crate::network::codec::Writes;
    out.write_f(tile.mass_driver_rotation)?;
    out.write_s(0)?; // TypeIO.writePlans empty
    Ok(())
}

fn apply_build_tower_tail(
    tile: &mut crate::network::world::DynamicTile,
    extra: &[u8],
) -> std::io::Result<()> {
    use crate::network::codec::Reads;
    let mut cursor = std::io::Cursor::new(extra);
    tile.mass_driver_rotation = cursor.read_f().unwrap_or(90.0);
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
        5..=20 | 200 | 201 | 228 | 229 | 239 | 244 | 249 | 251 | 252 | 281 | 282 |
        315 | 316 | 323 | 335 | 336 | 377..=396)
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
    if extra.is_empty() {
        return Ok(());
    }
    if let Some(stats) = crate::game::turrets::turret(tile.block) {
        use crate::network::buildings::turret;
        return turret::read_tail(tile, extra, revision, stats);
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
        257 | 258 | 260 => crate::network::buildings::conveyor::read_tail(tile, extra, revision),
        261 => crate::network::buildings::junction::read_tail(tile, extra, revision),
        271 => crate::network::buildings::driver::read_tail(tile, extra),
        262 | 263 | 293 | 294 => {
            crate::network::buildings::bridge::read_tail(tile, extra, revision)
        }
        259 | 264 | 265 | 268..=270 | 272..=274 | 278..=280 | 282 | 412 | 414 => {
            crate::network::buildings::distribution::read_tail(tile, extra, revision)
        }
        430 | 431 | 437..=442 | 445 | 446 => {
            crate::network::buildings::logic_io::read_tail(tile, extra, revision)
        }
        435 | 436 | 444 => crate::network::buildings::data::read_memory(tile, extra, revision),
        200 | 201 => {
            if extra.len() < 8 {
                return Err(Error::new(
                    ErrorKind::UnexpectedEof,
                    "truncated liquid crafter tail",
                ));
            }
            let progress = f32::from_be_bytes(extra[..4].try_into().unwrap());
            let time = crate::network::buildings::snapshot::generic_crafter_time(tile.block)
                .unwrap_or(1.0);
            tile.production_progress = if progress.is_finite() {
                progress.clamp(0.0, 1.0) * time
            } else {
                0.0
            };
            Ok(())
        }
        432..=434 | 443 => crate::network::buildings::processor::read_tail(tile, extra, revision),
        426 | 427 if revision >= 1 => crate::network::buildings::landing::read_launch(tile, extra),
        428 if !extra.is_empty() => crate::network::buildings::landing::read(tile, extra, revision),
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
        315 | 316 => {
            // GeneratorBuild writes productionEfficiency + generateTime, then
            // NuclearReactor/ImpactReactor append heat/warmup.
            if extra.len() >= 12 {
                tile.output_liquid_amount =
                    f32::from_be_bytes(extra[8..12].try_into().unwrap_or([0; 4]));
            } else if extra.len() >= 4 {
                tile.output_liquid_amount =
                    f32::from_be_bytes(extra[..4].try_into().unwrap_or([0; 4]));
            }
            Ok(())
        }
        335 | 336 if !extra.is_empty() => {
            let mut cursor = std::io::Cursor::new(extra);
            let time = cursor.read_f32::<BigEndian>()?;
            let warmup = cursor.read_f32::<BigEndian>()?;
            if !time.is_finite() || time < 0.0 || !(0.0..=1.0).contains(&warmup) {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "invalid beam drill state",
                ));
            }
            tile.transport_progress = time;
            tile.production_progress = warmup;
            Ok(())
        }
        377..=383 | 386..=396 => {
            crate::network::buildings::unit_block::read_tail(tile, extra).map(|_| ())
        }
        398..=409 | 416 | 417 => {
            let mut input = std::io::Cursor::new(extra);
            crate::network::buildings::payload::read(tile, &mut input, revision, 0)?;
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
        5..=20 => apply_construct_build_tail(tile, extra),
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
        384 | 385 => {
            if extra.len() >= 4 {
                tile.mass_driver_rotation =
                    f32::from_be_bytes(extra[..4].try_into().unwrap_or([0; 4]));
            }
            Ok(())
        }
        252 => apply_build_tower_tail(tile, extra),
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
pub(crate) fn read_carried_payload<R: crate::network::codec::Reads + std::io::Seek>(
    input: &mut R,
) -> std::io::Result<Option<crate::network::world::CarriedPayload>> {
    read_payload_at_depth(input, 0)
}

// Nested payload records have no inner length delimiter. A malformed count
// must fail the enclosing record, never shift its remaining fields.
const MAX_PAYLOAD_DEPTH: usize = 8;

pub(crate) fn read_payload_at_depth<R: crate::network::codec::Reads + std::io::Seek>(
    input: &mut R,
    depth: usize,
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
            let unit = read_unit_at_depth(input, class_id, depth + 1)?;
            Ok(Some(CarriedPayload::Unit(unit)))
        }
        1 => Ok(Some(CarriedPayload::Build(nested::read(input, depth + 1)?))),
        _ => Err(Error::new(ErrorKind::InvalidData, "invalid payload type")),
    }
}

fn read_write_base<R: crate::network::codec::Reads>(
    input: &mut R,
    tile: &mut crate::network::world::DynamicTile,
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
            let item = input.read_s()?;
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
            let liquid = input.read_s()?;
            let amount = input.read_f()?;
            if liquid >= 0 && amount.is_finite() && amount > 0.0 {
                tile.liquid_inventory.push((liquid, amount));
            }
        }
        if let Some((id, amount)) = tile
            .liquid_inventory
            .iter()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .copied()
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
        let _ = input.read_b()?;
        let _ = input.read_b()?;
    }
    if version == 4 {
        tile.modifiers.visible_flags = input.read_l()? as u64;
    }
    Ok(())
}

/// Revision numbers are local to a generated class. For example, TankUnit
/// already writes a modern abilities array at revision 2.
pub(crate) fn read_unit_write_preamble<R: crate::network::codec::Reads>(
    input: &mut R,
    class_id: u8,
) -> std::io::Result<(i16, Vec<f32>, Option<f32>)> {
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
    let current = revision == latest;
    let mut ability_data = Vec::new();
    if current || revision >= 5 {
        let count = input.read_b()?;
        if count > 127 {
            return Err(Error::new(ErrorKind::InvalidData, "invalid ability count"));
        }
        for _ in 0..count {
            ability_data.push(input.read_f()?);
        }
    } else {
        // Legacy units had one or two fixed floats in the preamble.
        input.read_f()?;
        if revision < 4 {
            input.read_f()?;
        }
    }
    if matches!(class_id, 36 | 49) {
        // The owning assembler's links restore its drone IDs after map load.
        let _ = input.read_i()?;
    }
    let mech_base_rotation =
        if (class_id == 4 && revision >= 7) || (current && matches!(class_id, 17 | 19 | 32)) {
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
    Ok((revision, ability_data, mech_base_rotation))
}

pub(crate) fn read_unit_write<R: crate::network::codec::Reads + std::io::Seek>(
    input: &mut R,
    class_id: u8,
) -> std::io::Result<crate::network::world::EnemyUnit> {
    read_unit_at_depth(input, class_id, 0)
}

fn read_unit_at_depth<R: crate::network::codec::Reads + std::io::Seek>(
    input: &mut R,
    class_id: u8,
    depth: usize,
) -> std::io::Result<crate::network::world::EnemyUnit> {
    use crate::network::units::controller::read_unit_controller;
    use crate::network::world::EnemyUnit;

    let (revision, ability_data, mech_base_rotation) = read_unit_write_preamble(input, class_id)?;
    let controller = read_unit_controller(input, 0)?;
    let elevation = input.read_f()?;
    let flag = input.read_d()?;
    let health = input.read_f()?;
    let _shooting = input.read_bool()?;
    let lifetime = if class_id == 39 { input.read_f()? } else { 0.0 };
    let _mine = input.read_i()?;
    let mounts = input.read_b()? as usize;
    for _ in 0..mounts {
        let _ = input.read_b()?;
        let _ = input.read_f()?;
        let _ = input.read_f()?;
    }
    let mut payloads = Vec::new();
    if matches!(class_id, 5 | 23 | 26 | 36) {
        let count = input.read_i()?;
        if !(0..=256).contains(&count) {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "invalid carried payload count",
            ));
        }
        for _ in 0..count {
            let payload = read_payload_at_depth(input, depth)?
                .ok_or_else(|| Error::new(ErrorKind::InvalidData, "empty unit payload"))?;
            payloads.push(payload);
        }
    }
    let plan_count = input.read_i()?;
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
            let block = input.read_s()?;
            if !crate::game::content::valid_content_id(1, block) {
                return Err(Error::new(ErrorKind::InvalidData, "invalid plan block"));
            }
            let rotation = input.read_b()? % 4;
            let has_config = input.read_b()? == 1;
            let config = crate::engine::typeio::read_object_bytes(input)?;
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
    let _spawned = input.read_bool()?;
    let item = input.read_s()?;
    let amount = input.read_i()?;
    let statuses = crate::network::units::unit_fields::read_statuses(input)?;
    let team = input.read_b()?;
    let missile_time = if class_id == 39 {
        let age = input.read_f()?;
        if !lifetime.is_finite() || lifetime < 0.0 || !age.is_finite() {
            return Err(Error::new(ErrorKind::InvalidData, "invalid timed unit age"));
        }
        (lifetime - age).clamp(0.0, lifetime)
    } else {
        0.0
    };
    let unit_type = input.read_s()?;
    let current = revision == crate::network::units::controller::unit_save_revision(class_id);
    let update_building = if current || revision >= 3 {
        input.read_bool()?
    } else {
        true
    };
    let (velocity_x, velocity_y) = if current || revision >= 4 {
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
    Ok(EnemyUnit {
        id: 0,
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
        items: if item >= 0 && amount > 0 {
            vec![(item, amount)]
        } else {
            Vec::new()
        },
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
        navanax_emp_reload: [0.0; 2],
        navanax_emp_side: [false; 2],
        navanax_lasers: Default::default(),
        missile_source_position: None,
        missile_source_generation: None,
        missile_time,
        status_agg: None,
        mech_base_rotation,
        ability_runtime: None,
        ability_data,
        drown_progress: 0.0,
        stored_order: if depth > 0 {
            // An unconfigured AI carries the null command byte. Do not
            // turn it into an explicit move when round-tripping a payload.
            controller
                .order
                .filter(|order| {
                    controller.explicit_command
                        || order.target_x.is_some()
                        || order.target_kind != 0
                        || order.stances != 0
                        || !order.queue.is_empty()
                })
                .map(Box::new)
        } else {
            None
        },
    })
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
    hasher.update(&write_msav_content_region()?);
    hasher.update(&write_map_for_world(world, 11)?);
    Ok(hasher.finish())
}

/// Hex form of [`msav_content_hash`].
pub fn msav_content_hash_hex(world: &MsavWorld<'_>) -> std::io::Result<String> {
    Ok(sha256_hex(&msav_content_hash(world)?))
}

#[cfg(test)]
mod tests;
