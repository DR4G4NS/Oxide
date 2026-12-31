//! Replace reference escapes with same-width literals for the syntax
//! parser. The visitor restores each reference at its original offset,
//! with the flags and capture numbering in effect there.
use super::{ast, Mode};
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
pub(in super::super) enum Comparison {
    Exact,
    Ascii,
    Unicode,
}

pub(super) fn mask(source: &str) -> String {
    let mut escaped = source.as_bytes().to_vec();
    let mut bytes = source.bytes().enumerate();
    while let Some((_, b)) = bytes.next() {
        if b != b'\\' {
            continue;
        }
        let Some((at, escape)) = bytes.next() else {
            break;
        };
        match escape {
            b'1'..=b'9' => escaped[at] = b'a',
            b'k' => {
                if let Some(rest) = source[at + 1..].strip_prefix('<') {
                    let n = rest.bytes().take_while(u8::is_ascii_alphanumeric).count();
                    if n > 0 && rest.as_bytes()[n..].starts_with(b">") {
                        escaped[at] = b'x';
                        escaped[at + 1] = b'{';
                        escaped[at + 2..at + 2 + n].fill(b'0');
                        escaped[at + 2 + n] = b'}';
                    }
                }
            }
            _ => (),
        }
    }
    String::from_utf8(escaped).expect("mask changes only ASCII characters")
}

#[derive(Default)]
pub(super) struct Groups {
    count: u32,
    names: BTreeMap<String, u32>,
}

impl Groups {
    pub(super) fn record(&mut self, group: &ast::Group, index: u32) {
        self.count = index;
        if let ast::GroupKind::CaptureName { name, .. } = &group.kind {
            self.names.insert(name.name.clone(), index);
        }
    }

    pub(super) fn reference(&self, source: &str, mode: Mode) -> Option<(u32, Comparison, usize)> {
        let after = source.strip_prefix('\\')?;
        let (group, len) = if let Some(rest) = after.strip_prefix("k<") {
            let (name, _) = rest.split_once('>')?;
            if !name.starts_with(|c: char| c.is_ascii_alphabetic())
                || !name.bytes().all(|b| b.is_ascii_alphanumeric())
            {
                return None;
            }
            (self.names.get(name).copied().unwrap_or(0), 4 + name.len())
        } else {
            let mut digits = after.bytes();
            let first = digits.next()?;
            if !(b'1'..=b'9').contains(&first) {
                return None;
            }
            let mut id = u32::from(first - b'0');
            let mut len = 2;
            // Only take more digits if that group has already opened.
            for b in digits.take_while(u8::is_ascii_digit) {
                let next = id.saturating_mul(10).saturating_add(u32::from(b - b'0'));
                if next > self.count {
                    break;
                }
                id = next;
                len += 1;
            }
            (id, len)
        };
        let kind = if !mode.fold {
            Comparison::Exact
        } else if mode.unicode_case {
            Comparison::Unicode
        } else {
            Comparison::Ascii
        };
        Some((group, kind, len))
    }
}
