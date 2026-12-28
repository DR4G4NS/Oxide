//! Vanilla input dialogs have no registered callbacks on a standalone
//! server. Still bound and consume their packet-local values.
use crate::network::codec::Reads;

/// Arc limits the encoded bytes per field, then charges Java String.length()
/// (UTF-16 units) to the form. No allocation or surrogate pairing is needed.
fn text(input: &mut &[u8], limit: usize) -> Option<usize> {
    let bytes = usize::from(input.read_us().ok()?);
    if bytes > limit || limit == 0 {
        return None;
    }
    let (mut encoded, rest) = input.split_at_checked(bytes)?;
    let mut units = 0;
    while let Some((&first, tail)) = encoded.split_first() {
        let count = match first {
            0x00..=0x7f => 0,
            0xc0..=0xdf => 1,
            0xe0..=0xef => 2,
            _ => return None,
        };
        let (continuation, next) = tail.split_at_checked(count)?;
        if continuation.iter().any(|&b| b & 0xc0 != 0x80) {
            return None;
        }
        units += 1;
        encoded = next;
    }
    *input = rest;
    Some(units)
}

pub(crate) fn valid_text_input_result_payload(mut input: &[u8]) -> bool {
    if input.read_i().is_err() {
        return false;
    }
    match input.read_b() {
        Ok(0) => input.is_empty(),
        Ok(1) => text(&mut input, u16::MAX as usize).is_some() && input.is_empty(),
        _ => false,
    }
}

/// TypeIO.readMenuResult, with the C2S menu ID and no serialized player.
pub(crate) fn valid_builder_result(mut input: &[u8]) -> bool {
    fn parse(input: &mut &[u8]) -> Option<()> {
        input.read_i().ok()?;
        input.read_l().ok()?;
        let mut budget = 6000;
        if input.read_bool().ok()? {
            budget -= text(input, 500)?;
        }
        let entries = input.read_us().ok()?;
        if entries > 500 {
            return None;
        }
        for _ in 0..entries {
            budget -= text(input, budget.min(1000))?;
            match input.read_b().ok()? {
                0 => {
                    input.read_f().ok()?;
                }
                1 => {
                    input.read_bool().ok()?;
                }
                2 => {
                    budget -= text(input, budget.min(1000))?;
                }
                _ => return None,
            }
        }
        Some(())
    }
    parse(&mut input).is_some() && input.is_empty()
}
