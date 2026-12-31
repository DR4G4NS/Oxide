//! Rust port of `mindustry.io.TypeIO` object codec, restricted to the subset
//! used by team build plans (`SaveVersion.writeTeamBlocks`/`readTeamBlocks`).
//!
//! Official authority: `core/src/mindustry/io/TypeIO.java` (writeObject /
//! readObject) and `core/src/mindustry/io/SaveVersion.java` (team blocks).
//! Raw tables round-trip verbatim. Live queues resolve saved content IDs
//! before writing configurations under the current header.

use super::world_stream::entity_content::EntityContent;
use byteorder::{BigEndian, ReadBytesExt, WriteBytesExt};
use std::io::{Cursor, Error, ErrorKind, Read, Seek, Write};

/// Maximum object nesting depth accepted while validating plan configs.
const MAX_NESTING: usize = 24;
/// `TypeIO.maxArraySize` used for `readObjectSafe` (build-plan context).
const MAX_ARRAY_SIZE: usize = 1000;
/// `TypeIO.maxByteArraySize`.
const MAX_BYTE_ARRAY_SIZE: usize = 40_000;
/// The Java queue reserves at most 1000 slots up front and reads every
/// entry. Bound aggregate allocation by the largest representable map,
/// independently of the number of team records. Never reserve an entire
/// untrusted count before reading the corresponding bytes.
pub(crate) fn plan_count<R: Read>(input: &mut R, remaining: &mut usize) -> std::io::Result<usize> {
    let n = input.read_i32::<BigEndian>()?;
    let n = usize::try_from(n)
        .ok()
        .filter(|n| *n <= *remaining)
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "invalid team plan count"))?;
    *remaining -= n;
    Ok(n)
}

pub(crate) const PLAN_BUDGET: usize = super::save_io::MAX_MAP_TILES;

/// One `BlockPlan` entry of a team: position, rotation, block ID and the raw
/// validated TypeIO config object that follows it.
#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct TeamBlockPlan {
    pub x: i16,
    pub y: i16,
    pub rotation: i16,
    pub block: i16,
    #[serde(default)]
    pub config: Vec<u8>,
}

impl TeamBlockPlan {
    /// Older records can omit config or keep local state after the object.
    /// Preserve the in-memory queue and emit just one TypeIO value.
    pub(crate) fn wire_config(&self) -> &[u8] {
        if self.config.first().is_none_or(|&tag| tag == 0) {
            return &[0];
        }
        let mut input = Cursor::new(&self.config);
        if read_object_bytes(&mut input).is_err() {
            return &[0];
        }
        &self.config[..input.position() as usize]
    }

    /// The stored schematic byte may be a router cursor. Tile.setBlock
    /// normalizes it on placement. Save readers preserve live cursors.
    pub(crate) fn placed_rotation(&self) -> u8 {
        self.rotation.rem_euclid(4) as u8
    }
}

/// `SaveVersion.writeTeamBlocks` payload: team ID → plans.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct TeamBlocks {
    #[serde(default)]
    pub teams: Vec<TeamPlans>,
}

#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct TeamPlans {
    pub team: i32,
    #[serde(default)]
    pub plans: Vec<TeamBlockPlan>,
}

impl TeamBlocks {
    /// Decodes the official team-blocks section. Returns the plans and the
    /// exact number of bytes consumed (callers re-emit the section verbatim,
    /// so a validated raw round trip is preserved).
    pub fn decode(bytes: &[u8]) -> std::io::Result<(Self, usize)> {
        let mut cursor = Cursor::new(bytes);
        let team_count = cursor.read_i32::<BigEndian>()?;
        if !(0..=256).contains(&team_count) {
            return Err(Error::new(ErrorKind::InvalidData, "invalid team count"));
        }
        let mut budget = PLAN_BUDGET;
        let mut teams = Vec::with_capacity(team_count as usize);
        for _ in 0..team_count {
            let team = cursor.read_i32::<BigEndian>()?;
            let plans_count = plan_count(&mut cursor, &mut budget)?;
            let mut plans = Vec::with_capacity(plans_count.min(1000));
            for _ in 0..plans_count {
                let x = cursor.read_i16::<BigEndian>()?;
                let y = cursor.read_i16::<BigEndian>()?;
                let rotation = cursor.read_i16::<BigEndian>()?;
                let block = cursor.read_i16::<BigEndian>()?;
                let config = read_object_bytes(&mut cursor)?;
                plans.push(TeamBlockPlan {
                    x,
                    y,
                    rotation,
                    block,
                    config,
                });
            }
            teams.push(TeamPlans { team, plans });
        }
        Ok((Self { teams }, cursor.position() as usize))
    }

    /// Encodes the official team-blocks section (`writeTeamBlocks`).
    pub fn encode(&self) -> std::io::Result<Vec<u8>> {
        let mut output = Vec::new();
        output.write_i32::<BigEndian>(
            i32::try_from(self.teams.len())
                .map_err(|_| Error::new(ErrorKind::InvalidData, "too many teams"))?,
        )?;
        for team in &self.teams {
            output.write_i32::<BigEndian>(team.team)?;
            output.write_i32::<BigEndian>(
                i32::try_from(team.plans.len())
                    .map_err(|_| Error::new(ErrorKind::InvalidData, "too many plans"))?,
            )?;
            for plan in &team.plans {
                output.write_i16::<BigEndian>(plan.x)?;
                output.write_i16::<BigEndian>(plan.y)?;
                output.write_i16::<BigEndian>(plan.rotation)?;
                output.write_i16::<BigEndian>(plan.block)?;
                output.write_all(plan.wire_config())?;
            }
        }
        Ok(output)
    }
}

fn skip_exact<R: Read>(cursor: &mut R, length: usize, label: &str) -> std::io::Result<()> {
    let mut buf = vec![0u8; length];
    cursor.read_exact(&mut buf).map_err(|err| {
        Error::new(
            ErrorKind::InvalidData,
            format!("truncated TypeIO {label}: {err}"),
        )
    })
}

/// Validates one TypeIO object (tag + payload) against the official
/// `TypeIO.readObject` grammar and returns its raw bytes, so callers can
/// re-emit the exact same object with `writeBuildPlan`. Requires a seekable
/// reader (every production call site passes a `Cursor`).
pub fn read_object_bytes<R: Read + Seek>(cursor: &mut R) -> std::io::Result<Vec<u8>> {
    read_object_bytes_nested(cursor, 0, None)
}

/// Plans and processor variables return to the live content header.
/// Resolve their references, including those inside Object[].
pub(crate) fn read_saved_object<R: Read + Seek>(
    cursor: &mut R,
    ids: &EntityContent,
) -> std::io::Result<Vec<u8>> {
    read_object_bytes_nested(cursor, 0, Some(ids))
}

fn read_object_bytes_nested<R: Read + Seek>(
    cursor: &mut R,
    depth: usize,
    ids: Option<&EntityContent>,
) -> std::io::Result<Vec<u8>> {
    if depth > MAX_NESTING {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "TypeIO object nesting exceeds safety limit",
        ));
    }
    let start = cursor.stream_position()?;
    let tag = cursor.read_u8()?;
    match tag {
        0 => {} // null
        1 => {
            cursor.read_i32::<BigEndian>()?;
        }
        2 => {
            cursor.read_i64::<BigEndian>()?;
        }
        3 => {
            cursor.read_f32::<BigEndian>()?;
        }
        4 => {
            use crate::network::codec::{Reads, Writes};
            let text = cursor.read_typeio_string()?;
            if ids.is_some() {
                let Some(value) = text else {
                    return Ok(vec![0]);
                };
                let mut config = vec![4];
                config.write_typeio_string(Some(&value))?;
                return Ok(config);
            }
        }
        5 | 9 | 23 => {
            let kind = if tag == 23 { 16 } else { cursor.read_u8()? };
            let id = cursor.read_i16::<BigEndian>()?;
            if let Some(ids) = ids {
                let Some(id) = ids.content(kind, id) else {
                    return Ok(vec![0]);
                };
                if tag == 9 && crate::game::campaign::tree::by_id(kind, id).is_none() {
                    return Ok(vec![0]);
                }
                // UnitCommand is Content when TypeIO writes it again.
                let mut out = vec![if tag == 9 { 9 } else { 5 }, kind];
                out.extend(id.to_be_bytes());
                return Ok(out);
            }
        }
        6 => {
            let length = cursor.read_i16::<BigEndian>()? as usize;
            if length > MAX_ARRAY_SIZE {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "TypeIO int sequence exceeds safety limit",
                ));
            }
            skip_exact(cursor, length * 4, "int sequence")?;
        }
        7 => {
            cursor.read_i32::<BigEndian>()?;
            cursor.read_i32::<BigEndian>()?;
        }
        8 => {
            let length = usize::from(cursor.read_u8()?);
            skip_exact(cursor, length * 4, "Point2 array")?;
        }
        10 => {
            let flag = cursor.read_u8()?;
            if ids.is_some() {
                return Ok(vec![10, u8::from(flag == 1)]);
            }
        }
        11 => {
            cursor.read_f64::<BigEndian>()?;
        }
        12 => {
            cursor.read_i32::<BigEndian>()?;
        }
        13 => {
            cursor.read_i16::<BigEndian>()?;
        }
        14 => {
            let length = usize::try_from(cursor.read_i32::<BigEndian>()?)
                .map_err(|_| Error::new(ErrorKind::InvalidData, "negative byte array length"))?;
            if length > MAX_BYTE_ARRAY_SIZE {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "TypeIO byte array exceeds safety limit",
                ));
            }
            skip_exact(cursor, length, "byte array")?;
        }
        15 => {
            cursor.read_u8()?;
            if ids.is_some() {
                return Ok(vec![0]);
            }
        }
        16 => {
            let length = usize::try_from(cursor.read_i32::<BigEndian>()?)
                .map_err(|_| Error::new(ErrorKind::InvalidData, "negative boolean array length"))?;
            if length > MAX_ARRAY_SIZE {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "TypeIO boolean array exceeds safety limit",
                ));
            }
            skip_exact(cursor, length, "boolean array")?;
        }
        17 => {
            let saved = cursor.read_i32::<BigEndian>()?;
            if let Some(id) = ids.and_then(|ids| ids.actors.get(&saved)) {
                let mut out = vec![17];
                out.extend(id.to_be_bytes());
                return Ok(out);
            }
        }
        18 => {
            let length = cursor.read_i16::<BigEndian>()? as usize;
            if length > MAX_ARRAY_SIZE {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "TypeIO Vec2 array exceeds safety limit",
                ));
            }
            skip_exact(cursor, length * 8, "Vec2 array")?;
        }
        19 => {
            cursor.read_f32::<BigEndian>()?;
            cursor.read_f32::<BigEndian>()?;
        }
        20 => {
            cursor.read_u8()?;
        }
        21 => {
            let length = usize::try_from(cursor.read_i16::<BigEndian>()?)
                .map_err(|_| Error::new(ErrorKind::InvalidData, "negative int array length"))?;
            if length > MAX_ARRAY_SIZE {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "TypeIO int array exceeds safety limit",
                ));
            }
            skip_exact(cursor, length * 4, "int array")?;
        }
        22 => {
            let length = usize::try_from(cursor.read_i32::<BigEndian>()?)
                .map_err(|_| Error::new(ErrorKind::InvalidData, "negative object array length"))?;
            if length > MAX_ARRAY_SIZE {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "TypeIO object array exceeds safety limit",
                ));
            }
            let mut out = vec![22];
            out.extend((length as i32).to_be_bytes());
            for _ in 0..length {
                out.extend(read_object_bytes_nested(cursor, depth + 1, ids)?);
            }
            return Ok(out);
        }
        other => {
            return Err(Error::new(
                ErrorKind::InvalidData,
                format!("unknown TypeIO object tag {other}"),
            ));
        }
    }
    let end = cursor.stream_position()?;
    cursor.seek(std::io::SeekFrom::Start(start))?;
    let mut raw = vec![0u8; (end - start) as usize];
    cursor.read_exact(&mut raw)?;
    Ok(raw)
}

/// Serializes a raw (already validated) TypeIO object — the `writeBuildPlan`
/// counterpart of `read_object_bytes`. The bytes are trusted as validated.
pub fn write_object_bytes<W: Write>(cursor: &mut W, raw: &[u8]) -> std::io::Result<()> {
    cursor.write_all(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(config: &[u8]) {
        let mut input = Cursor::new(config);
        let read = read_object_bytes(&mut input).unwrap();
        assert_eq!(read, config);
        let mut output = Vec::new();
        write_object_bytes(&mut output, &read).unwrap();
        assert_eq!(output, config);
    }

    #[test]
    fn typeio_plan_configs_round_trip() {
        round_trip(&[0]); // null
        round_trip(&[1, 0, 0, 0, 42]); // Integer
        round_trip(&[3, 0x3f, 0x80, 0, 0]); // Float
        round_trip(&[4, 1, 0, 3, b'a', b'b', b'c']); // String
        round_trip(&[4, 0]); // null string
        round_trip(&[5, 2, 0, 18]); // Content: type 2, id 18
        round_trip(&[7, 0, 0, 1, 0, 0, 0, 2, 0]); // Point2(256, 512)
        round_trip(&[10, 1]); // Boolean
        round_trip(&[11, 0, 0, 0, 0, 0, 0, 0, 0]); // Double
        round_trip(&[12, 0, 0, 0, 0]); // Building box
        round_trip(&[19, 0, 0, 0, 0, 0, 0, 0, 0]); // Vec2
        round_trip(&[20, 1]); // Team
        round_trip(&[23, 0, 4]); // UnitCommand id 4
        round_trip(&[14, 0, 0, 0, 3, 9, 8, 7]); // byte[3]
        round_trip(&[16, 0, 0, 0, 2, 1, 0]); // boolean[2]
        round_trip(&[6, 0, 2, 0, 0, 0, 5, 0, 0, 0, 6]); // IntSeq(5,6)
        round_trip(&[18, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]); // Vec2[1]
        round_trip(&[22, 0, 0, 0, 2, 0, 1, 0, 0, 0, 7]); // Object[null, Integer 7]
        round_trip(&[21, 0, 2, 0, 0, 0, 1, 0, 0, 0, 2]); // int[2] (official writeInts: short length)
    }

    #[test]
    fn typeio_rejects_oversized_arrays() {
        let mut input = Cursor::new([14u8, 0, 0, 0x30, 0x00, 0x00]);
        assert!(read_object_bytes(&mut input).is_err());
        let mut input = Cursor::new([6u8, 0x04, 0x00]);
        assert!(read_object_bytes(&mut input).is_err());
        let mut input = Cursor::new([99u8]);
        assert!(read_object_bytes(&mut input).is_err());
    }

    #[test]
    fn old_plans_without_config_keep_the_next_record_and_marker_aligned() {
        let plans: TeamBlocks = serde_json::from_str(
            r#"{"teams":[{"team":1,"plans":[
            {"x":4,"y":7,"rotation":0,"block":217},
            {"x":5,"y":7,"rotation":0,"block":217,"config":[127]},
            {"x":6,"y":7,"rotation":0,"block":217,"config":[1,0,0,0,2,254,7]},
            {"x":7,"y":7,"rotation":0,"block":217,"config":[5,1]}
        ]}]}"#,
        )
        .unwrap();
        let mut packet = plans.encode().unwrap();
        let end = packet.len();
        packet.extend_from_slice(b"{}");
        let (decoded, count) = TeamBlocks::decode(&packet).unwrap();
        for p in &decoded.teams[0].plans {
            assert_eq!(
                p.config,
                if p.x == 6 {
                    vec![1, 0, 0, 0, 2]
                } else {
                    vec![0]
                }
            );
        }
        assert_eq!(count, end);
        assert!(plans.teams[0].plans[0].config.is_empty());
        assert_eq!(plans.teams[0].plans[2].config.len(), 7);
        let canonical = decoded.encode().unwrap();
        assert_eq!(canonical, packet[..end]);
    }

    #[test]
    fn team_blocks_decode_encode_round_trip() {
        let plans = TeamBlocks {
            teams: vec![
                TeamPlans {
                    team: 1,
                    plans: vec![TeamBlockPlan {
                        x: 10,
                        y: 20,
                        rotation: 1,
                        block: 257,
                        config: vec![1, 0, 0, 0, 42],
                    }],
                },
                TeamPlans {
                    team: 2,
                    plans: vec![
                        TeamBlockPlan {
                            x: 1,
                            y: 2,
                            rotation: 0,
                            block: 98,
                            config: vec![0],
                        },
                        TeamBlockPlan {
                            x: 3,
                            y: 4,
                            rotation: 2,
                            block: 100,
                            config: vec![7, 0, 0, 1, 0, 0, 0, 2, 0],
                        },
                    ],
                },
            ],
        };
        let encoded = plans.encode().unwrap();
        let (decoded, consumed) = TeamBlocks::decode(&encoded).unwrap();
        assert_eq!(consumed, encoded.len());
        assert_eq!(decoded, plans);
    }
}
