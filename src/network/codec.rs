#![allow(dead_code)]

use byteorder::{BigEndian, ReadBytesExt, WriteBytesExt};
use std::io::{Error, ErrorKind, Read, Write};
use tracing::{debug, error, trace};

pub trait Reads: Read {
    fn read_b(&mut self) -> std::io::Result<u8> {
        self.read_u8()
    }

    fn read_bool(&mut self) -> std::io::Result<bool> {
        Ok(self.read_u8()? != 0)
    }

    fn read_s(&mut self) -> std::io::Result<i16> {
        self.read_i16::<BigEndian>()
    }

    fn read_us(&mut self) -> std::io::Result<u16> {
        self.read_u16::<BigEndian>()
    }

    fn read_i(&mut self) -> std::io::Result<i32> {
        self.read_i32::<BigEndian>()
    }

    fn read_f(&mut self) -> std::io::Result<f32> {
        self.read_f32::<BigEndian>()
    }

    fn read_d(&mut self) -> std::io::Result<f64> {
        self.read_f64::<BigEndian>()
    }

    fn read_l(&mut self) -> std::io::Result<i64> {
        self.read_i64::<BigEndian>()
    }

    fn read_utf(&mut self) -> std::io::Result<String> {
        read_modified_utf8_public(self)
    }

    fn read_typeio_string(&mut self) -> std::io::Result<Option<String>> {
        let tag = self.read_u8()?;
        if tag == 0 {
            return Ok(None);
        }
        read_modified_utf8_public(self).map(Some)
    }
}

/// Java `DataInput.readUTF` (modified UTF-8): u16 byte length followed by the
/// MUTF-8 payload. Unlike plain UTF-8, code points above U+FFFF are encoded as
/// a 6-byte surrogate pair and NUL as 0xC0 0x80, so byte counts differ from
/// `String::as_bytes` for emoji etc. The official client uses
/// `DataOutput.writeUTF`/`DataInput.readUTF` (arc `Writes.str`/`Reads.str`)
/// for every protocol string (names, chat, messages, TypeIO strings), so a
/// plain-UTF-8 codec desyncs the stream whenever a multibyte character is
/// present.
pub fn read_modified_utf8_public<R: Read + ?Sized>(r: &mut R) -> std::io::Result<String> {
    let len = r.read_u16::<BigEndian>()?;
    let mut buf = vec![0u8; len as usize];
    r.read_exact(&mut buf)?;
    if buf.is_ascii() {
        return Ok(String::from_utf8(buf).expect("ASCII is valid UTF-8"));
    }
    let units = decode_modified_utf8_units(&buf)?;
    String::from_utf16(&units)
        .map_err(|_| Error::new(ErrorKind::InvalidData, "invalid MUTF-8 surrogate pair"))
}

/// DataInput.readUTF works in Java char units. A message block can contain a
/// lone surrogate at a print limit. Ordinary protocol strings still require
/// valid pairs when converted to a Rust String.
pub(crate) fn decode_modified_utf8_units(buf: &[u8]) -> std::io::Result<Vec<u16>> {
    let mut units = Vec::with_capacity(buf.len());
    let mut input = buf.iter().copied();
    let invalid = || Error::new(ErrorKind::InvalidData, "malformed MUTF-8 sequence");
    while let Some(first) = input.next() {
        let (value, rest) = match first {
            0..=127 => (first, 0),
            0xc0..=0xdf => (first & 31, 1),
            0xe0..=0xef => (first & 15, 2),
            _ => return Err(invalid()),
        };
        let mut code = u16::from(value);
        for _ in 0..rest {
            let byte = input
                .next()
                .filter(|b| b & 0xc0 == 0x80)
                .ok_or_else(invalid)?;
            code = (code << 6) | u16::from(byte & 63);
        }
        units.push(code);
    }
    Ok(units)
}

impl<R: Read + ?Sized> Reads for R {}

pub trait Writes: Write {
    fn write_b(&mut self, val: u8) -> std::io::Result<()> {
        self.write_u8(val)
    }

    fn write_bool(&mut self, val: bool) -> std::io::Result<()> {
        self.write_u8(if val { 1 } else { 0 })
    }

    fn write_s(&mut self, val: i16) -> std::io::Result<()> {
        self.write_i16::<BigEndian>(val)
    }

    fn write_us(&mut self, val: u16) -> std::io::Result<()> {
        self.write_u16::<BigEndian>(val)
    }

    fn write_d(&mut self, val: f64) -> std::io::Result<()> {
        self.write_f64::<BigEndian>(val)
    }

    fn write_i(&mut self, val: i32) -> std::io::Result<()> {
        self.write_i32::<BigEndian>(val)
    }

    fn write_f(&mut self, val: f32) -> std::io::Result<()> {
        self.write_f32::<BigEndian>(val)
    }

    fn write_l(&mut self, val: i64) -> std::io::Result<()> {
        self.write_i64::<BigEndian>(val)
    }

    fn write_utf(&mut self, val: &str) -> std::io::Result<()> {
        let bytes = encode_modified_utf8(val);
        let len = u16::try_from(bytes.len()).map_err(|_| {
            Error::new(ErrorKind::InvalidInput, "string exceeds 65535 MUTF-8 bytes")
        })?;
        self.write_u16::<BigEndian>(len)?;
        self.write_all(&bytes)
    }

    fn write_typeio_string(&mut self, val: Option<&str>) -> std::io::Result<()> {
        match val {
            Some(v) => {
                self.write_u8(1)?;
                self.write_utf(v)
            }
            None => self.write_u8(0),
        }
    }
}

/// Java `DataOutput.writeUTF` (modified UTF-8). ASCII is 1 byte; U+0000 is
/// 0xC0 0x80; U+0080..U+07FF is 2 bytes; U+0800..U+FFFF is 3 bytes; code
/// points above U+FFFF are encoded as a 6-byte surrogate pair (3 bytes per
/// surrogate half). Byte-for-byte identical to what the official client
/// produces with `Writes.str`, which keeps every protocol string in sync.
pub fn encode_modified_utf8(val: &str) -> Vec<u8> {
    encode_modified_utf8_units(val.encode_utf16())
}

pub(crate) fn encode_modified_utf8_units(units: impl Iterator<Item = u16>) -> Vec<u8> {
    let mut out = Vec::with_capacity(units.size_hint().0);
    for unit in units {
        match unit {
            1..=0x7f => out.push(unit as u8),
            0..=0x7ff => {
                out.extend_from_slice(&[0xc0 | (unit >> 6) as u8, 0x80 | (unit & 63) as u8])
            }
            _ => out.extend_from_slice(&[
                0xe0 | (unit >> 12) as u8,
                0x80 | ((unit >> 6) & 63) as u8,
                0x80 | (unit & 63) as u8,
            ]),
        }
    }
    out
}

impl<W: Write + ?Sized> Writes for W {}

pub fn compress_lz4(data: &[u8]) -> Vec<u8> {
    lz4_flex::block::compress(data)
}

pub fn decompress_lz4(
    data: &[u8],
    uncompressed_size: usize,
) -> Result<Vec<u8>, lz4_flex::block::DecompressError> {
    lz4_flex::block::decompress(data, uncompressed_size)
}

pub const FRAMEWORK_MESSAGE_ID: i8 = -2;
/// ArcNet client read buffer. TcpConnection counts the packet header
/// and the on-wire body, excluding the outer TCP length.
pub const MAX_PACKET_SIZE: usize = 25_000;
pub const PACKET_HEADER_SIZE: usize = 4;
pub const MAX_PAYLOAD_SIZE: usize = MAX_PACKET_SIZE - PACKET_HEADER_SIZE;
/// PacketSerializer uses a separate 32 KiB scratch buffer. Its writer
/// stores the position in a signed short before deciding to compress.
pub(crate) const MAX_SERIALIZER_PAYLOAD: usize = i16::MAX as usize;
/// `ArcNetProvider.PacketSerializer`: payloads shorter than this skip LZ4
/// (`length < 36 || pack instanceof StreamChunk`).
pub const PACKET_COMPRESS_MIN_BYTES: usize = 36;
/// Framework `StreamChunk` packet id (Net.packetId 1). Never LZ4-compressed.
pub const STREAM_CHUNK_WIRE_ID: u8 = 1;

/// Java `PacketSerializer.write` compression predicate (desktop 158.1).
pub fn should_lz4_compress(packet_id: u8, uncompressed_len: usize) -> bool {
    uncompressed_len >= PACKET_COMPRESS_MIN_BYTES && packet_id != STREAM_CHUNK_WIRE_ID
}

pub fn read_packet<R: Read>(mut r: R) -> std::io::Result<Vec<u8>> {
    let id = r.read_b()?;
    if id as i8 == FRAMEWORK_MESSAGE_ID {
        let mut buf = vec![id];
        r.read_to_end(&mut buf)?;
        trace!("Read framework message: {} bytes", buf.len());
        return Ok(buf);
    }

    let packet_id = id;
    let uncompressed_len = r.read_us()? as usize;
    let compressed = r.read_b()? != 0;
    let limit = if compressed {
        MAX_SERIALIZER_PAYLOAD
    } else {
        MAX_PAYLOAD_SIZE
    };
    if uncompressed_len > limit {
        return Err(Error::new(
            ErrorKind::InvalidData,
            format!("packet declares {uncompressed_len} bytes, limit is {limit}"),
        ));
    }

    let mut payload = Vec::new();
    r.take((MAX_PAYLOAD_SIZE + 1) as u64)
        .read_to_end(&mut payload)?;
    if payload.len() > MAX_PAYLOAD_SIZE {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "serialized packet too large",
        ));
    }
    trace!(
        "Read packet payload: id={}, uncompressed_len={}, compressed={}, payload_len={}",
        packet_id,
        uncompressed_len,
        compressed,
        payload.len()
    );

    let decompressed = if compressed {
        decompress_lz4(&payload, uncompressed_len)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))?
    } else {
        payload
    };
    if decompressed.len() != uncompressed_len {
        return Err(Error::new(
            ErrorKind::InvalidData,
            format!(
                "packet decoded to {} bytes, expected {uncompressed_len}",
                decompressed.len()
            ),
        ));
    }

    let mut final_buf = vec![packet_id];
    final_buf.extend(decompressed);
    Ok(final_buf)
}

pub fn write_packet<W: Write>(
    mut w: W,
    packet_id: u8,
    payload: &[u8],
    compress: bool,
) -> std::io::Result<()> {
    if payload.len() > MAX_SERIALIZER_PAYLOAD {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            format!("packet payload is too large: {} bytes", payload.len()),
        ));
    }
    let encoded = compress.then(|| compress_lz4(payload));
    let body = encoded.as_deref().unwrap_or(payload);
    // LZ4 can grow the input. Reject before writing even the header.
    if body.len() > MAX_PAYLOAD_SIZE {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            format!("serialized packet body is too large: {} bytes", body.len()),
        ));
    }
    w.write_b(packet_id)?;
    w.write_us(payload.len() as u16)?;
    w.write_b(u8::from(compress))?;
    w.write_all(body)?;
    trace!(
        "Wrote packet: id={}, compressed={}, orig_len={}, body_len={}",
        packet_id,
        compress,
        payload.len(),
        body.len()
    );
    Ok(())
}

/// Reads a TCP packet prefixed with Kryonet/ArcNet 2-byte length header
pub fn read_tcp_packet<R: Read>(mut r: R) -> std::io::Result<Vec<u8>> {
    let tcp_len = r.read_u16::<BigEndian>()? as usize;
    if tcp_len > MAX_PACKET_SIZE {
        error!(
            "TCP Packet size {} exceeds maximum limit of {}",
            tcp_len, MAX_PACKET_SIZE
        );
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "TCP Packet size {} exceeds maximum limit of {}",
                tcp_len, MAX_PACKET_SIZE
            ),
        ));
    }
    let mut tcp_buf = vec![0u8; tcp_len];
    r.read_exact(&mut tcp_buf)?;
    debug!("Read TCP packet frame of length {}", tcp_len);
    read_packet(std::io::Cursor::new(tcp_buf))
}

/// PacketSerializer body using the official 158.1 LZ4 threshold.
pub fn write_serialized_packet<W: Write>(
    w: W,
    packet_id: u8,
    payload: &[u8],
) -> std::io::Result<()> {
    write_packet(
        w,
        packet_id,
        payload,
        should_lz4_compress(packet_id, payload.len()),
    )
}

/// Writes a TCP packet prefixed with Kryonet/ArcNet 2-byte length header
pub fn write_tcp_packet<W: Write>(
    mut w: W,
    packet_id: u8,
    payload: &[u8],
    compress: bool,
) -> std::io::Result<()> {
    let mut frame = Vec::new();
    write_packet(&mut frame, packet_id, payload, compress)?;
    let tcp_len = u16::try_from(frame.len()).map_err(|_| {
        Error::new(
            ErrorKind::InvalidInput,
            "serialized ArcNet frame exceeds 65535 bytes",
        )
    })?;
    w.write_u16::<BigEndian>(tcp_len)?;
    w.write_all(&frame)?;
    debug!("Wrote TCP packet frame of length {}", tcp_len);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modified_utf8_matches_java_writeutf_semantics() {
        // Emoji (U+1F600) is 4 bytes in UTF-8 but 6 bytes (surrogate pair)
        // in Java modified UTF-8; NUL is 2 bytes; ASCII is unchanged.
        let emoji = "a😀b";
        let bytes = encode_modified_utf8(emoji);
        assert_eq!(bytes.len(), 1 + 6 + 1);
        // high surrogate 0xD83D -> ED A0 BD, low surrogate 0xDE00 -> ED B8 80
        assert_eq!(&bytes[1..4], &[0xED, 0xA0, 0xBD]);
        assert_eq!(&bytes[4..7], &[0xED, 0xB8, 0x80]);

        let nul = encode_modified_utf8("\u{0}");
        assert_eq!(nul, vec![0xC0, 0x80]);

        // round-trip through the Read trait
        let mut data = Vec::new();
        data.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
        data.extend_from_slice(&bytes);
        let decoded = read_modified_utf8_public(&mut std::io::Cursor::new(&data)).unwrap();
        assert_eq!(decoded, emoji);

        // accented latin-1 (2 bytes in both encodings)
        let acc = encode_modified_utf8("éñ");
        assert_eq!(acc, "éñ".as_bytes());
        let mut data = Vec::new();
        data.extend_from_slice(&(acc.len() as u16).to_be_bytes());
        data.extend_from_slice(&acc);
        assert_eq!(
            read_modified_utf8_public(&mut std::io::Cursor::new(&data)).unwrap(),
            "éñ"
        );

        // CJK (3 bytes in both)
        let cjk = encode_modified_utf8("中文");
        assert_eq!(cjk, "中文".as_bytes());
    }

    #[test]
    fn modified_utf8_separates_java_char_units_from_rust_strings() {
        let units: Vec<u16> = (0..=u16::MAX).collect();
        let encoded = encode_modified_utf8_units(units.iter().copied());
        assert_eq!(decode_modified_utf8_units(&encoded).unwrap(), units);
        for bad in [
            &[0x80][..],
            &[0xc2],
            &[0xc0, 0],
            &[0xe0, 0x80],
            &[0xe0, 65, 66],
            &[0xf0, 0x90, 0x80, 0x80],
        ] {
            assert!(decode_modified_utf8_units(bad).is_err());
        }
        let mut half = &[0, 3, 0xed, 0xa0, 0x80][..];
        assert!(half.read_utf().is_err());
    }

    #[test]
    fn typeio_string_uses_modified_utf8() {
        use std::io::Write as _;
        let mut out = Vec::new();
        out.write_typeio_string(Some("test 😀")).unwrap();
        let mut cur = std::io::Cursor::new(&out[..]);
        assert_eq!(
            cur.read_typeio_string().unwrap().as_deref(),
            Some("test 😀")
        );
    }

    #[test]
    fn lz4_expansion_and_bad_declared_lengths_never_escape_the_packet_budget() {
        use rand::{rngs::StdRng, RngCore, SeedableRng};

        let mut body = vec![0; MAX_PAYLOAD_SIZE];
        StdRng::seed_from_u64(0x1609).fill_bytes(&mut body);
        assert!(compress_lz4(&body).len() > MAX_PAYLOAD_SIZE);
        let mut frame = Vec::new();
        assert!(write_packet(&mut frame, 3, &body, true).is_err());
        assert!(frame.is_empty());
        write_tcp_packet(&mut frame, 3, &body, false).unwrap();
        assert_eq!(frame.len(), MAX_PACKET_SIZE + 2);
        assert_eq!(&read_tcp_packet(&frame[..]).unwrap()[1..], body.as_slice());

        let mut short = Vec::new();
        write_packet(&mut short, 3, &[2; 128], true).unwrap();
        for size in [127u16, 129, 32_768] {
            short[1..3].copy_from_slice(&size.to_be_bytes());
            assert_eq!(
                read_packet(&short[..]).unwrap_err().kind(),
                ErrorKind::InvalidData
            );
        }
        short[1..3].copy_from_slice(&128u16.to_be_bytes());
        short.resize(MAX_PACKET_SIZE + 1, 0);
        assert!(read_packet(&short[..]).is_err());
    }

    #[test]
    fn packet_serializer_lz4_threshold_matches_arcnet_provider() {
        let small = vec![7u8; PACKET_COMPRESS_MIN_BYTES - 1];
        assert!(!should_lz4_compress(46, small.len()));
        let mut body = Vec::new();
        write_serialized_packet(&mut body, 46, &small).unwrap();
        assert_eq!(body[3], 0);

        let large = vec![7u8; PACKET_COMPRESS_MIN_BYTES];
        assert!(should_lz4_compress(46, large.len()));
        let mut body = Vec::new();
        write_serialized_packet(&mut body, 46, &large).unwrap();
        assert_eq!(body[3], 1);
        assert!(should_lz4_compress(0, large.len()));
        assert!(!should_lz4_compress(STREAM_CHUNK_WIRE_ID, large.len()));
    }

    #[test]
    fn truncated_serializer_body_is_rejected() {
        assert!(read_packet(std::io::Cursor::new(&[] as &[u8])).is_err());
        assert!(read_packet(std::io::Cursor::new(&[46u8])).is_err());
        assert!(read_packet(std::io::Cursor::new(&[46u8, 0, 4])).is_err());
        assert!(read_packet(std::io::Cursor::new(&[46u8, 0, 4, 0, 1])).is_err());
    }
}
