//! MapMarkers is an Arc UBJSON IntMap, both in MSAV and in NetworkIO.
//! Retain the original field values verbatim. Editing a label must not
//! reinterpret another marker's float bits, vertices or future properties.
use super::ubjson_len;
use std::{
    collections::BTreeMap,
    io::{Error, ErrorKind, Result},
};

pub(crate) type Fields = BTreeMap<String, Vec<u8>>;
#[derive(Clone, Debug, Default)]
pub(crate) struct Map(pub BTreeMap<i32, Fields>);

fn invalid() -> Error {
    Error::new(ErrorKind::InvalidData, "invalid map marker data")
}

fn take<'a>(input: &mut &'a [u8], length: usize) -> Result<&'a [u8]> {
    input.split_off(..length).ok_or_else(invalid)
}

fn string<'a>(input: &mut &'a [u8]) -> Result<&'a str> {
    let n = match take(input, 1)?[0] {
        b'i' => usize::from(take(input, 1)?[0]),
        b'I' => usize::from(u16::from_be_bytes(take(input, 2)?.try_into().unwrap())),
        b'l' => u32::from_be_bytes(take(input, 4)?.try_into().unwrap()) as usize,
        _ => return Err(invalid()),
    };
    std::str::from_utf8(take(input, n)?).map_err(|_| invalid())
}

fn entries(mut input: &[u8], mut f: impl FnMut(&str, &[u8]) -> Result<()>) -> Result<()> {
    if take(&mut input, 1)? != b"{" {
        return Err(invalid());
    }
    while input.first() != Some(&b'}') {
        let name = string(&mut input)?;
        let len = ubjson_len(input, 0)?;
        let value = take(&mut input, len)?;
        f(name, value)?;
    }
    if input.len() != 1 {
        return Err(invalid());
    }
    Ok(())
}

fn key(buf: &mut Vec<u8>, s: &str) {
    if s.len() <= 127 {
        buf.extend([b'i', s.len() as u8]);
    } else if s.len() <= 32767 {
        buf.push(b'I');
        buf.extend((s.len() as u16).to_be_bytes());
    } else {
        buf.push(b'l');
        buf.extend((s.len() as u32).to_be_bytes());
    }
    buf.extend_from_slice(s.as_bytes());
}

pub(crate) fn text(s: &str) -> Vec<u8> {
    let mut bytes = vec![b'S'];
    key(&mut bytes, s);
    bytes
}

pub(crate) fn read_text(bytes: &[u8]) -> Option<&str> {
    let mut input = bytes.strip_prefix(b"S")?;
    let s = string(&mut input).ok()?;
    input.is_empty().then_some(s)
}

pub(crate) fn integer(n: i32) -> Vec<u8> {
    let mut bytes = vec![b'l'];
    bytes.extend(n.to_be_bytes());
    bytes
}

pub(crate) fn number(bytes: &[u8]) -> Option<f32> {
    let (&kind, v) = bytes.split_first()?;
    Some(match kind {
        b'i' => f32::from(*v.first()? as i8),
        b'U' => f32::from(*v.first()?),
        b'I' => f32::from(i16::from_be_bytes(v.try_into().ok()?)),
        b'l' => i32::from_be_bytes(v.try_into().ok()?) as f32,
        b'L' => i64::from_be_bytes(v.try_into().ok()?) as f32,
        b'd' => f32::from_be_bytes(v.try_into().ok()?),
        b'D' => f64::from_be_bytes(v.try_into().ok()?) as f32,
        _ => return None,
    })
}

pub(crate) fn float(n: f32) -> Vec<u8> {
    let mut bytes = vec![b'd'];
    bytes.extend(n.to_be_bytes());
    bytes
}

pub(crate) fn boolean(value: bool) -> Vec<u8> {
    vec![if value { b'T' } else { b'F' }]
}

pub(crate) fn object<'a>(entries: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> Vec<u8> {
    let mut bytes = vec![b'{'];
    for (name, value) in entries {
        key(&mut bytes, name);
        bytes.extend_from_slice(value);
    }
    bytes.push(b'}');
    bytes
}

pub(crate) fn fields(bytes: &[u8]) -> Result<Fields> {
    let mut fields = Fields::new();
    entries(bytes, |name, value| {
        if fields.len() >= 256 || fields.insert(name.to_owned(), value.to_vec()).is_some() {
            return Err(invalid());
        }
        Ok(())
    })?;
    Ok(fields)
}

pub(crate) fn point(fields: &mut Fields, name: &str, x: Option<f32>, y: Option<f32>) {
    if x.is_none() && y.is_none() {
        return;
    }
    let mut pos = fields
        .get(name)
        .and_then(|v| self::fields(v).ok())
        .unwrap_or_default();
    if let Some(x) = x {
        pos.insert("x".into(), float(x));
    }
    if let Some(y) = y {
        pos.insert("y".into(), float(y));
    }
    fields.insert(name.into(), body(&pos));
}

pub(crate) fn vertices(bytes: &[u8]) -> Result<[f32; 24]> {
    let mut data = bytes
        .strip_prefix(b"[")
        .and_then(|v| v.strip_suffix(b"]"))
        .ok_or_else(invalid)?;
    let mut points = [0.; 24];
    if let Some(mut packed) = data.strip_prefix(b"$d#") {
        let n = ubjson_len(packed, 0)?;
        if number(take(&mut packed, n)?) != Some(24.) {
            return Err(invalid());
        }
        for v in &mut points {
            *v = f32::from_be_bytes(take(&mut packed, 4)?.try_into().unwrap());
        }
        data = packed;
    } else {
        for v in &mut points {
            let n = ubjson_len(data, 0)?;
            *v = number(take(&mut data, n)?).ok_or_else(invalid)?;
        }
    }
    if !data.is_empty() {
        return Err(invalid());
    }
    Ok(points)
}

pub(crate) fn quad(values: [f32; 24]) -> Vec<u8> {
    let mut bytes = vec![b'['];
    for value in values {
        bytes.push(b'd');
        bytes.extend(value.to_be_bytes());
    }
    bytes.push(b']');
    bytes
}

fn body(fields: &Fields) -> Vec<u8> {
    object(fields.iter().map(|(k, v)| (k.as_str(), v.as_slice())))
}

impl Map {
    pub(crate) fn decode(bytes: &[u8]) -> Result<Self> {
        let mut objects = BTreeMap::new();
        entries(bytes, |name, bytes| {
            let id = name.parse::<i32>().map_err(|_| invalid())?;
            let fields = fields(bytes)?;
            if objects.len() >= 20_000 || objects.insert(id, fields).is_some() {
                return Err(invalid());
            }
            Ok(())
        })?;
        Ok(Self(objects))
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut bytes = vec![b'{'];
        for (id, fields) in &self.0 {
            key(&mut bytes, &id.to_string());
            bytes.extend(body(fields));
        }
        bytes.push(b'}');
        bytes
    }
}

#[cfg(test)]
pub(crate) fn localized_template(locales: &str) -> Vec<u8> {
    use super::*;
    let mut data = decompress_limited(embedded_template(), "world").unwrap();
    let (start, end) = locate_network_metadata_range(&data).unwrap();
    let mut info = read_network_metadata(&data).unwrap();
    info.locales = locales.to_owned();
    data.splice(start..end, encode_network_metadata(&info).unwrap());
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(&data).unwrap();
    encoder.finish().unwrap()
}
