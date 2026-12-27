//! Circular transfers keep the original insertion clock. Vanilla serializes
//! the entire backing array, including the last slot after an item leaves.
use super::distribution::invalid;
use crate::{
    game::content::item_stats,
    network::codec::{Reads, Writes},
};
use serde::{Deserialize, Serialize};
use std::io::{Cursor, Result};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Format {
    Junction,
    Bridge,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Buffer {
    used: u8,
    words: Vec<i64>,
}

impl Format {
    fn encode(self, item: i16, time: f32) -> i64 {
        let stamp = i64::from(time.to_bits());
        let id = i64::from(item as u16);
        match self {
            Self::Junction => (stamp << 16) | id,
            Self::Bridge => (stamp << 32) | (id << 16) | 0xffff,
        }
    }
    fn decode(self, raw: i64) -> (i16, f32) {
        let shift = if self == Self::Junction { 0 } else { 16 };
        (
            (raw >> shift) as i16,
            f32::from_bits((raw >> (shift + 16)) as u32),
        )
    }
}

impl Buffer {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            used: 0,
            words: vec![0; capacity],
        }
    }
    pub(crate) fn len(&self) -> usize {
        usize::from(self.used)
    }
    pub(crate) fn valid(&self, format: Format, capacity: usize) -> bool {
        self.words.len() == capacity
            && self.len() <= capacity
            && self
                .iter(format)
                .all(|(id, time)| item_stats(id).is_some() && time.is_finite())
    }
    pub(crate) fn push(&mut self, format: Format, id: i16, time: f32) -> bool {
        let n = self.len();
        let Some(slot) = self.words.get_mut(n) else {
            return false;
        };
        *slot = format.encode(id, time);
        self.used += 1;
        true
    }
    pub(crate) fn iter(&self, format: Format) -> impl Iterator<Item = (i16, f32)> + '_ {
        self.words
            .iter()
            .take(self.len())
            .map(move |&raw| format.decode(raw))
    }
    pub(crate) fn ready(&self, format: Format, now: f32, delay: f32) -> Option<i16> {
        let (id, then) = self.iter(format).next()?;
        // A clock reset on world load also releases an old head.
        (now < then || now >= then + delay).then_some(id)
    }
    pub(crate) fn pop(&mut self) {
        let n = self.len();
        if n > 0 {
            self.words.copy_within(1..n, 0);
            self.used -= 1;
        }
    }
    pub(crate) fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        out.write_b(self.used)?;
        out.write_b(self.words.len() as u8)?;
        for &word in &self.words {
            out.write_l(word)?;
        }
        Ok(())
    }
    pub(crate) fn read(
        r: &mut Cursor<&[u8]>,
        format: Format,
        capacity: usize,
        legacy: bool,
    ) -> Result<Self> {
        let mut b = Self::new(capacity);
        let n = r.read_b()?;
        let len = r.read_b()?;
        if n > len || len > 127 || usize::from(n) > capacity {
            return Err(invalid("invalid transport buffer length"));
        }
        // ItemBuffer.read clamps a completely full queue to length - 1.
        // DirectionalItemBuffer keeps its full index across a reload.
        b.used = match format {
            Format::Bridge => n.min(len.saturating_sub(1)),
            Format::Junction => n,
        };
        for i in 0..usize::from(len) {
            let word = r.read_l()?;
            if let Some(slot) = b.words.get_mut(i) {
                *slot = if legacy {
                    format.encode(i16::from(word as u8), f32::from_bits((word >> 8) as u32))
                } else {
                    word
                };
            }
        }
        if !b.valid(format, capacity) {
            return Err(invalid("invalid transport payload"));
        }
        Ok(b)
    }
}
