//! The static-fog-data custom chunk stores a signed visibility bit and
//! a seven-bit positive run length per byte, in row-major map order.
use super::*;
use byteorder::{BigEndian, ReadBytesExt};
use std::io::{self, Error, ErrorKind, Read};

pub(crate) const NAME: &str = "static-fog-data";

fn invalid() -> Error {
    Error::new(ErrorKind::InvalidData, "invalid static fog data")
}

impl Fog {
    pub fn encode(&self) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        out.push(u8::try_from(self.teams.len()).map_err(|_| invalid())?);
        out.extend_from_slice(&(self.width as i16).to_be_bytes());
        out.extend_from_slice(&(self.height as i16).to_be_bytes());
        let size = (self.width * self.height) as usize;
        for (team, view) in &self.teams {
            out.push(*team);
            let mut start = 0;
            while start < size {
                let status = view.explored.get(start);
                let mut next = start + 1;
                while next < size && next - start < 127 && view.explored.get(next) == status {
                    next += 1;
                }
                out.push((u8::from(status) << 7) | (next - start) as u8);
                start = next;
            }
        }
        Ok(out)
    }

    /// Match the enclosing map before allocating, and reject a zero-length
    /// or overhanging run rather than corrupting the next team's mask.
    pub fn decode(mut input: &[u8], width: i32, height: i32) -> io::Result<Self> {
        let count = input.read_u8()?;
        if i32::from(input.read_i16::<BigEndian>()?) != width
            || i32::from(input.read_i16::<BigEndian>()?) != height
            || width <= 0
            || height <= 0
            || width.saturating_mul(height) > 4_000_000
        {
            return Err(invalid());
        }
        let size = (width * height) as usize;
        let mut result = Self {
            width,
            height,
            static_enabled: true,
            ..Default::default()
        };
        let mut buf = [0; 1];
        for _ in 0..count {
            let team = input.read_u8()?;
            if result.teams.contains_key(&team) || input.len() < size.div_ceil(127) {
                return Err(invalid());
            }
            let mut explored = Mask::new(size);
            let mut start = 0;
            while start < size {
                input.read_exact(&mut buf)?;
                let end = start + usize::from(buf[0] & 127);
                if end == start || end > size {
                    return Err(invalid());
                }
                if buf[0] >= 128 {
                    explored.set(start, end);
                }
                start = end;
            }
            result.teams.insert(
                team,
                TeamView {
                    explored,
                    ..Default::default()
                },
            );
        }
        if !input.is_empty() {
            return Err(invalid());
        }
        Ok(result)
    }
}
