//! Read the base designs of an installed vanilla release. A JAR is only
//! opened as a ZIP file. No class loading, asset extraction or JVM is needed.
use crate::{
    engine::typeio::{read_object_bytes, TeamBlockPlan},
    game::{
        block_names::block_id_from_name,
        content::{block_size, block_stats, valid_content_id},
        unit_types::core_block_unit_type,
    },
    network::codec::Reads,
};
use flate2::read::ZlibDecoder;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Cursor, Read},
    path::Path,
};
use zip::ZipArchive;

const MAX_ENTRY: usize = 1024 * 1024;
const MAX_BLOCKS: usize = 128 * 128;
const MAX_CATALOG: usize = 512;
const MAX_EXPANDED: usize = 16 * 1024 * 1024;

/// Runtime builders only draw from `groups`. Keep map generation's
/// resource pumps and starting cores out of that selection stream.
#[derive(Default)]
pub struct BaseParts {
    pub(crate) groups: BTreeMap<Option<i16>, Vec<Design>>,
    pub(crate) cores: Vec<Design>,
    pub(crate) liquids: BTreeMap<i16, Vec<Design>>,
}

#[derive(Clone, Debug)]
pub(crate) struct Design {
    pub width: i16,
    pub height: i16,
    pub center: (i16, i16),
    pub score: f32,
    pub tiles: Vec<TeamBlockPlan>,
}

fn bad(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}
fn bounded(stream: impl Read) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    stream.take((MAX_ENTRY + 1) as u64).read_to_end(&mut data)?;
    if data.len() > MAX_ENTRY {
        return Err(bad("oversized base design"));
    }
    Ok(data)
}

/// The MSCH reader is shared by installed AI designs and launch loadouts. Keep
/// validation and content ID mapping identical before classifying a design.
pub(crate) struct Schematic {
    pub width: i16,
    pub height: i16,
    pub tiles: Vec<TeamBlockPlan>,
}

impl Schematic {
    pub fn read(path: &Path) -> io::Result<Self> {
        let raw = bounded(File::open(path)?)?;
        let mut limit = MAX_ENTRY;
        Self::decode(&raw, &mut limit)
    }

    pub fn decode(raw: &[u8], budget: &mut usize) -> io::Result<Self> {
        let Some([version @ 0..=1, input @ ..]) = raw.strip_prefix(b"msch") else {
            return Err(bad("expected MSCH v0 or v1"));
        };
        let bytes = bounded(ZlibDecoder::new(input))?;
        *budget = budget
            .checked_sub(bytes.len())
            .ok_or_else(|| bad("base design catalog too large"))?;
        let mut data = Cursor::new(&bytes[..]);
        let (width, height) = (data.read_s()?, data.read_s()?);
        if !(1..=128).contains(&width) || !(1..=128).contains(&height) {
            return Err(bad("bad dimensions"));
        }
        let mut mappings = None;
        for _ in 0..data.read_b()? {
            let name = data.read_utf()?;
            let value = data.read_utf()?;
            if name == "contentMap" {
                // Schematics.write uses Arc's minimal notation, including
                // unquoted numeric content types and hyphenated names.
                let strict = crate::network::units::arc_json_to_strict(&value);
                let names: BTreeMap<u8, BTreeMap<String, i16>> = serde_json::from_str(&strict)
                    .map_err(|_| bad("invalid schematic content map"))?;
                let mut mapper = BTreeMap::new();
                for (kind, entries) in names {
                    for (name, old) in entries {
                        let id = match kind {
                            1 => block_id_from_name(&name),
                            _ => crate::game::campaign::tree::content(&name)
                                .filter(|node| node.kind == kind)
                                .map(|node| node.id),
                        }
                        .ok_or_else(|| bad("unknown vanilla schematic content"))?;
                        if mapper.insert((kind, old), id).is_some() {
                            return Err(bad("duplicate schematic content ID"));
                        }
                    }
                }
                mappings = Some(mapper);
            }
        }
        let mut blocks = Vec::new();
        for _ in 0..data.read_b()? {
            let name = data.read_utf()?;
            let key = super::world_stream::block_name_fallback(&name);
            // Known placeholders for obsolete buildings are discarded by
            // Schematics.read. Reject names outside the vanilla registry.
            let id = match block_id_from_name(key) {
                Some(421..=425) => 0,
                Some(block) => block,
                None if key != name || name == "vestige" => 0,
                None => return Err(bad(&format!("unknown block {name}"))),
            };
            blocks.push(id);
        }
        let count = data.read_i()? as usize;
        if count > MAX_BLOCKS {
            return Err(bad("too many blocks"));
        }
        let mut tiles = Vec::with_capacity(count);
        for _ in 0..count {
            let block = *blocks
                .get(data.read_b()? as usize)
                .ok_or_else(|| bad("invalid block index"))?;
            let (x, y) = (data.read_s()?, data.read_s()?);
            if !(0..width).contains(&x) || !(0..height).contains(&y) {
                return Err(bad("invalid block position"));
            }
            let mut config = if *version == 0 {
                legacy_config(block, data.read_i()?, x, y)
            } else {
                read_object_bytes(&mut data)?
            };
            if let [5, kind, hi, lo] = config.as_mut_slice() {
                let mut id = i16::from_be_bytes([*hi, *lo]);
                if let Some(mapper) = mappings.as_ref().filter(|_| *version == 1) {
                    id = *mapper
                        .get(&(*kind, id))
                        .ok_or_else(|| bad("missing schematic content ID"))?;
                    [*hi, *lo] = id.to_be_bytes();
                }
                if !valid_content_id(*kind, id) {
                    return Err(bad("invalid schematic content ID"));
                }
            }
            let rotation = i16::from(data.read_b()?);
            if block == 0 {
                continue;
            }
            tiles.push(TeamBlockPlan {
                x,
                y,
                block,
                rotation,
                config,
            });
        }
        if data.position() as usize != bytes.len() {
            return Err(bad("trailing schematic data"));
        }
        Ok(Self {
            width,
            height,
            tiles,
        })
    }
}

/// Early schematics stored one int per block. Point targets were
/// schematic coordinates, whereas TypeIO points are building-relative.
fn legacy_config(block: i16, value: i32, x: i16, y: i16) -> Vec<u8> {
    match block {
        264 | 265 | 270 | 412 | 414 => {
            let kind = if block == 414 { 4 } else { 0 };
            if let Ok(id) = i16::try_from(value) {
                if valid_content_id(kind, id) {
                    let [hi, lo] = id.to_be_bytes();
                    return vec![5, kind, hi, lo];
                }
            }
            vec![0]
        }
        262 | 263 | 271 | 293 | 294 => {
            let dx = (value >> 16) - i32::from(x);
            let dy = i32::from(value as i16) - i32::from(y);
            let mut point = vec![7];
            point.extend_from_slice(&dx.to_be_bytes());
            point.extend_from_slice(&dy.to_be_bytes());
            point
        }
        420 => {
            let [a, b, c, d] = value.to_be_bytes();
            vec![1, a, b, c, d]
        }
        _ => vec![0],
    }
}

impl BaseParts {
    pub fn load(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        if file.metadata()?.len() > 256 * 1024 * 1024 {
            return Err(bad("base design archive too large"));
        }
        Self::from_archive(ZipArchive::new(file)?)
    }

    pub(crate) fn from_archive(mut jar: ZipArchive<File>) -> io::Result<Self> {
        let names = bounded(jar.by_name("basepartnames")?)?;
        let index = std::str::from_utf8(&names).map_err(|_| bad("invalid base design index"))?;
        let mut result = Self::default();
        let mut budget = MAX_EXPANDED;
        for (i, name) in index.lines().enumerate() {
            if i >= MAX_CATALOG
                || !name.ends_with(".msch")
                || name.len() > 128
                || name.contains(['/', '\\'])
            {
                return Err(bad("invalid base design entry"));
            }
            let raw = bounded(jar.by_name(&format!("baseparts/{name}"))?)?;
            result
                .parse(&raw, &mut budget)
                .map_err(|e| bad(&format!("{name}: {e}")))?;
        }
        if result.is_empty() {
            return Err(bad("archive contains no base designs"));
        }
        for designs in result
            .groups
            .values_mut()
            .chain(result.liquids.values_mut())
            .chain([&mut result.cores])
        {
            designs.sort_by(|a, b| a.score.total_cmp(&b.score));
        }
        Ok(result)
    }

    pub fn len(&self) -> usize {
        self.groups.values().map(Vec::len).sum()
    }
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    fn parse(&mut self, raw: &[u8], budget: &mut usize) -> io::Result<()> {
        let Schematic {
            width,
            height,
            tiles: schematic,
        } = Schematic::decode(raw, budget)?;
        let mut tiles = Vec::with_capacity(schematic.len());
        let mut needed = None;
        let mut core = false;
        let mut liquid = None;
        let (mut sx, mut sy, mut n) = (0i32, 0i32, 0i32);
        let mut score = 0.;
        for tile in schematic {
            let TeamBlockPlan {
                x,
                y,
                block,
                ref config,
                ..
            } = tile;
            if core_block_unit_type(block).is_some() {
                core = true;
            }
            let stats = block_stats(block);
            if stats.sandbox_only {
                if let [5, ty, hi, lo] = config.as_slice() {
                    let id = i16::from_be_bytes([*hi, *lo]);
                    if !valid_content_id(*ty, id) {
                        return Err(bad("invalid resource"));
                    }
                    match ty {
                        0 => needed = Some(id),
                        4 => liquid = Some(id),
                        _ => (),
                    }
                }
                continue;
            }
            if stats.resource_anchor {
                let extra = i32::from(block_size(block).is_multiple_of(2));
                sx += 2 * i32::from(x) + extra;
                sy += 2 * i32::from(y) + extra;
                n += 2;
            }
            score += stats.base_score;
            tiles.push(tile);
        }
        if !tiles.is_empty() {
            let center = if n == 0 {
                (width / 2, height / 2)
            } else {
                ((sx / n) as i16, (sy / n) as i16)
            };
            let list = if core {
                &mut self.cores
            } else if let Some(id) = liquid {
                self.liquids.entry(id).or_default()
            } else {
                self.groups.entry(needed).or_default()
            };
            list.push(Design {
                width,
                height,
                center,
                score,
                tiles,
            });
        }
        Ok(())
    }
}

fn quarter((x, y): (i16, i16), dir: i16) -> (i16, i16) {
    if dir > 0 {
        (y.wrapping_neg(), x)
    } else {
        (y, x.wrapping_neg())
    }
}

fn turn_links(block: i16, config: &mut Vec<u8>, dir: i16) {
    if config.first() == Some(&14) && crate::game::logic_blocks::logic_stats(block).ipt > 0 {
        // Processor programs encode their links in a second, compressed
        // container. Rotate link coordinates without rewriting the program.
        if let Some(mut code) = config
            .get(5..)
            .and_then(crate::logic::parse_logic_container)
        {
            for link in &mut code.links {
                *link = quarter(*link, dir);
            }
            if let Ok(bytes) = code.compress() {
                config.truncate(1);
                config.extend((bytes.len() as i32).to_be_bytes());
                config.extend(bytes);
            }
        }
        return;
    }
    match config.as_mut_slice() {
        [7, point @ ..] if point.len() == 8 => {
            let x = i32::from_be_bytes(point[..4].try_into().unwrap());
            let y = i32::from_be_bytes(point[4..].try_into().unwrap());
            let (x, y) = if dir > 0 {
                (y.wrapping_neg(), x)
            } else {
                (y, x.wrapping_neg())
            };
            point[..4].copy_from_slice(&x.to_be_bytes());
            point[4..].copy_from_slice(&y.to_be_bytes());
        }
        [8, _, links @ ..] => {
            for point in links.as_chunks_mut::<4>().0 {
                let x = i16::from_be_bytes([point[0], point[1]]);
                let y = i16::from_be_bytes([point[2], point[3]]);
                let (x, y) = quarter((x, y), dir);
                point[..2].copy_from_slice(&x.to_be_bytes());
                point[2..].copy_from_slice(&y.to_be_bytes());
            }
        }
        _ => (),
    }
}

impl Design {
    /// Rotation uses each building's center. For a two-tile block the
    /// anchor is half a tile below and left of that center. Link offsets
    /// are vectors and rotate around zero.
    pub(crate) fn rotated(&self, steps: i16) -> Self {
        let mut out = self.clone();
        let (ax, ay) = (self.width / 2, self.height / 2);
        let dir = steps.signum();
        for _ in 0..steps.unsigned_abs() {
            let (cx, cy) = quarter((out.center.0 - ax, out.center.1 - ay), dir);
            out.center = (cx + ax, cy + ay);
            let (ox, oy) = (out.width / 2, out.height / 2);
            for tile in &mut out.tiles {
                let adjust = i16::from(block_size(tile.block).is_multiple_of(2));
                let (x, y) = quarter((tile.x - ox, tile.y - oy), dir);
                tile.x = ox + x - if dir > 0 { adjust } else { 0 };
                tile.y = oy + y - if dir < 0 { adjust } else { 0 };
                tile.rotation = (tile.rotation + dir).rem_euclid(4);
                turn_links(tile.block, &mut tile.config, dir);
            }
            std::mem::swap(&mut out.width, &mut out.height);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_schematics_remap_typed_filters_and_relative_targets() {
        use crate::network::codec::Writes;
        use flate2::{write::ZlibEncoder, Compression};
        use std::io::Write;
        let ids = (0..447).map(|id| crate::game::block_names::block_name_from_id(id).unwrap());
        let historical = [
            "thermal-pump",
            "alloy-smelter",
            "turbine-generator",
            "mass-conveyor",
            "dart-ship-pad",
            "spirit-factory",
            "command-center",
            "basic-reconstructor",
            "block-loader",
            "fabricator",
            "block-unloader",
            "block-forge",
            "cliffs",
            "sand",
            "deepwater",
            "sporerocks",
            "holostone-wall",
            "ice-wall",
            "vestige",
        ];
        let values: [i32; 12] = [
            0,
            1,
            -1,
            2,
            10,
            11,
            21,
            22,
            i32::MIN,
            i32::MAX,
            0x00010002,
            -0x20003,
        ];
        let mut trace = vec![];
        for name in ids.chain(historical) {
            let mut raw = vec![];
            raw.write_s(16).unwrap();
            raw.write_s(16).unwrap();
            raw.extend_from_slice(&[0, 1]);
            raw.write_utf(name).unwrap();
            raw.write_i(values.len() as i32).unwrap();
            for (i, value) in values.iter().enumerate() {
                raw.push(0);
                raw.write_s(i as i16 + 1).unwrap();
                raw.write_s(6).unwrap();
                raw.write_i(*value).unwrap();
                raw.push((i % 4) as u8);
            }
            let mut zip = ZlibEncoder::new(b"msch\x00".to_vec(), Compression::fast());
            zip.write_all(&raw).unwrap();
            let mut msch = zip.finish().unwrap();
            let mut limit = MAX_ENTRY;
            let design = Schematic::decode(&msch, &mut limit).unwrap();
            assert_eq!(limit, MAX_ENTRY - raw.len());
            if name == "sorter" {
                assert_eq!(design.tiles[1].config, [5, 0, 0, 1]);
                assert_eq!(design.tiles[2].config, [0]);
                assert_eq!(design.tiles[7].config, [0]);
            }
            if name == "mass-driver" {
                assert_eq!(
                    design.tiles[10].config,
                    [7, 255, 255, 255, 246, 255, 255, 255, 252]
                );
            }
            trace.write_i(msch.len() as i32).unwrap();
            trace.extend_from_slice(&msch);
            trace.write_i(design.tiles.len() as i32).unwrap();
            for tile in design.tiles {
                for v in [tile.x, tile.y, tile.block, tile.rotation] {
                    trace.write_s(v).unwrap();
                }
                trace.write_s(tile.config.len() as i16).unwrap();
                trace.extend(tile.config);
            }
            msch[4] = 2;
            assert!(Schematic::decode(&msch, &mut limit).is_err());
        }
        if let Ok(dir) = std::env::var("OXIDE_CORE_FIXTURES") {
            std::fs::write(format!("{dir}/legacy-schematics.bin"), trace).unwrap();
        }
    }

    #[test]
    fn base_import_refuses_bad_lengths_and_unknown_references() {
        use flate2::{write::ZlibEncoder, Compression};
        use std::io::Write;
        for bytes in [
            &[0, 2, 0, 2, 0, 0, 0, 0, 0, 1, 0][..],
            &[0, 1, 0, 1, 0, 0, 127, 255, 255, 255],
            &[0, 0, 0, 1],
            &vec![0; MAX_ENTRY + 1],
        ] {
            let mut enc = ZlibEncoder::new(b"msch\x01".to_vec(), Compression::fast());
            enc.write_all(bytes).unwrap();
            let raw = enc.finish().unwrap();
            let mut budget = MAX_EXPANDED;
            let mut parts = BaseParts::default();
            assert!(parts.parse(&raw, &mut budget).is_err());
            assert!(parts.is_empty());
        }
    }

    #[test]
    fn base_designs_sort_anchors_rotate_multiblocks_and_transform_relative_links() {
        use crate::network::codec::Writes;
        let single = Design {
            width: 7,
            height: 5,
            center: (1, 2),
            score: 1.,
            tiles: vec![TeamBlockPlan {
                block: 217,
                x: 2,
                y: 2,
                rotation: 2,
                config: vec![8, 1, 0, 2, 255, 253],
            }],
        };
        let turned = single.rotated(1);
        let t = &turned.tiles[0];
        assert_eq!((t.x, t.y, t.rotation), (2, 1, 3));
        assert_eq!(t.config, [8, 1, 0, 3, 0, 2]);
        assert_eq!(turned.center, (3, 0));
        assert_eq!(single.rotated(0).tiles, single.tiles);
        let Some(directory) = std::env::var_os("OXIDE_BASE_FIXTURES") else {
            return;
        };
        let path =
            std::env::var_os("OXIDE_BASE_JAR").expect("local JAR required for the external check");
        let registry = BaseParts::load(Path::new(&path)).unwrap();
        assert_eq!(registry.len(), 168);
        assert_eq!(registry.groups[&None].len(), 27);
        let mut data = Vec::new();
        let mut tiles = 0;
        let groups = registry
            .groups
            .iter()
            .map(|(id, designs)| (id.unwrap_or(-1), designs))
            .chain([(-2, &registry.cores)])
            .chain(
                registry
                    .liquids
                    .iter()
                    .map(|(id, designs)| (-3 - *id, designs)),
            );
        let mut total = 0;
        for (id, group) in groups {
            data.write_s(id).unwrap();
            total += group.len();
            data.write_i(group.len() as i32).unwrap();
            for design in group {
                data.write_f(design.score).unwrap();
                for steps in -2..=2 {
                    let rotated = design.rotated(steps);
                    data.write_s(rotated.width).unwrap();
                    data.write_s(rotated.height).unwrap();
                    data.write_s(rotated.center.0).unwrap();
                    data.write_s(rotated.center.1).unwrap();
                    data.write_i(rotated.tiles.len() as i32).unwrap();
                    for t in rotated.tiles {
                        data.write_s(t.block).unwrap();
                        data.write_s(t.x).unwrap();
                        data.write_s(t.y).unwrap();
                        data.write_s(t.rotation).unwrap();
                        data.push(t.placed_rotation());
                        data.write_i(t.config.len() as i32).unwrap();
                        data.extend(t.config);
                        tiles += 1;
                    }
                }
            }
        }
        eprintln!("base registry parts={total} tiles={tiles}");
        std::fs::write(Path::new(&directory).join("base-registry.bin"), data).unwrap();
    }
}
