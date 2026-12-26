//! Replace the built-in exploration chunk without re-encoding adjacent
//! custom data. The bytes of unrelated entries and their order are stable.
use super::{advance, write_utf, BigEndian, Cursor, Error, ErrorKind, ReadBytesExt};
use crate::game::fog::{codec::NAME, Fog};
use std::io::Result;
use std::ops::Range;

struct Directory {
    count: i32,
    entry: Range<usize>,
    data: Option<Range<usize>>,
}

fn directory(raw: &[u8]) -> Result<Directory> {
    let mut cursor = Cursor::new(raw);
    let count = cursor.read_i32::<BigEndian>()?;
    if !(0..=256).contains(&count) {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "invalid custom chunk count",
        ));
    }
    let mut result = Directory {
        count,
        entry: raw.len()..raw.len(),
        data: None,
    };
    for _ in 0..count {
        let start = cursor.position() as usize;
        let length = usize::from(cursor.read_u16::<BigEndian>()?);
        let name = cursor.position() as usize;
        advance(&mut cursor, length, raw.len())?;
        let n = cursor.read_u32::<BigEndian>()? as usize;
        let body = cursor.position() as usize;
        advance(&mut cursor, n, raw.len())?;
        if &raw[name..name + length] == NAME.as_bytes() {
            if result.data.is_some() {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "duplicate static fog chunk",
                ));
            }
            result.data = Some(body..body + n);
            result.entry = start..body + n;
        }
    }
    if cursor.position() != raw.len() as u64 {
        return Err(Error::new(ErrorKind::InvalidData, "trailing custom data"));
    }
    Ok(result)
}

pub(crate) fn load(raw: &[u8], width: i32, height: i32) -> Result<Fog> {
    match directory(raw)?.data {
        Some(range) => Fog::decode(&raw[range], width, height),
        None => Ok(Fog::default()),
    }
}

pub(crate) fn replace(raw: &[u8], bytes: Option<&[u8]>) -> Result<Vec<u8>> {
    let old = directory(raw)?;
    let count = old.count - i32::from(old.data.is_some()) + i32::from(bytes.is_some());
    if count > 256 {
        return Err(Error::new(ErrorKind::InvalidData, "too many custom chunks"));
    }
    let mut out = count.to_be_bytes().to_vec();
    out.extend_from_slice(&raw[4..old.entry.start]);
    if let Some(bytes) = bytes {
        write_utf(&mut out, NAME)?;
        let len = i32::try_from(bytes.len())
            .map_err(|_| Error::new(ErrorKind::InvalidData, "oversized static fog chunk"))?;
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(bytes);
    }
    out.extend_from_slice(&raw[old.entry.end..]);
    Ok(out)
}
