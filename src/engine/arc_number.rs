//! Decimal inputs to StringMap.getFloat and logic constants share Arc's
//! numeric conventions. Combining digits before the division matters for
//! a saved clock exactly halfway between two consecutive floats.

// Arc reads one UTF-16 code unit per digit. Every decimal block in the
// Basic Multilingual Plane has exactly ten consecutive values. Digits
// outside it span two units and fail on the first surrogate.
pub(crate) fn digit(c: char, radix: u32) -> Option<u32> {
    if c.is_ascii() {
        return c.to_digit(radix);
    }
    const ZEROES: &[u16] = &[
        0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66, 0xde6,
        0xe50, 0xed0, 0xf20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80, 0x1a90,
        0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0,
        0xff10,
    ];
    let unit = u16::try_from(c as u32).ok()?;
    if matches!(c, 'Ａ'..='Ｆ' | 'ａ'..='ｆ') {
        return char::from((unit - 0xfee0) as u8).to_digit(radix);
    }
    let end = ZEROES.partition_point(|&start| start <= unit);
    let value = u32::from(unit - ZEROES[end.checked_sub(1)?]);
    (value < 10 && value < radix).then_some(value)
}

fn decimal<T: std::str::FromStr>(s: &str) -> Option<T> {
    if s.is_ascii() {
        return s.parse().ok();
    }
    let mut normalized = String::with_capacity(s.len());
    for c in s.chars() {
        normalized.push(match c {
            '+' | '-' => c,
            _ => char::from_digit(digit(c, 10)?, 10)?,
        });
    }
    normalized.parse().ok()
}

/// Integer.parseInt accepts the entire signed range, including the minimum.
pub(crate) fn signed(s: &str) -> Option<i32> {
    decimal(s)
}

/// Strings.canParseInt uses the minimum as its failure sentinel.
pub(crate) fn index(s: &str) -> Option<i32> {
    signed(s).filter(|&n| n != i32::MIN)
}

pub(crate) fn nonnegative(s: &str) -> Option<u32> {
    u32::try_from(signed(s)?).ok()
}

fn integer(s: &str) -> Option<i64> {
    decimal(s).filter(|&v| v != i64::MIN)
}

fn significand(s: &str) -> Option<f64> {
    let Some((units, fraction)) = s.split_once('.') else {
        return integer(s).map(|v| v as f64);
    };
    let units = if units.is_empty() { 0 } else { integer(units)? };
    if units < 0 {
        return None;
    }
    if fraction.is_empty() {
        return Some(units as f64);
    }

    // Extra decimals are checked for syntax but do not contribute.
    let used = fraction
        .char_indices()
        .nth(18)
        .map_or(fraction.len(), |(i, _)| i);
    let (digits, extra) = fraction.split_at(used);
    if !extra.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let tail = integer(digits).filter(|&v| v >= 0)?;
    let scale = 10_i64.pow(digits.chars().count() as u32);
    let combined = units.checked_mul(scale).and_then(|n| n.checked_add(tail));
    Some(match combined {
        Some(n) => n as f64 / scale as f64,
        None => units as f64 + tail as f64 / scale as f64,
    })
}

pub(crate) fn parse(tag: &str) -> Option<f64> {
    let raw = tag.strip_suffix(['f', 'F', '.']).unwrap_or(tag);
    let value = raw.strip_prefix(['-', '+']).unwrap_or(raw);
    if !value.contains(['.', 'e', 'E']) {
        let n = integer(value)?;
        return Some(if raw.starts_with('-') { -n } else { n } as f64);
    }
    let magnitude = match value.split_once(['e', 'E']) {
        None => significand(value)?,
        Some((mantissa, power)) => significand(mantissa)? * 10f64.powf(integer(power)? as f64),
    };
    Some(if raw.starts_with('-') {
        -magnitude
    } else {
        magnitude
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_commands_and_radices_consume_individual_utf16_units() {
        assert_eq!(signed("-２１４７４８３６４８"), Some(i32::MIN));
        assert_eq!(index("-2147483648"), None);
        assert_eq!(index("+٤０१"), Some(401));
        assert_eq!(nonnegative("۲147483648"), None);
        assert_eq!(nonnegative("-０"), Some(0));
        assert_eq!(index("𝟙"), None);
        assert_eq!(parse("١.２٥e+２"), Some(125.));
        assert_eq!(parse("0.123456789012345678٩"), None);

        let mut data = Vec::new();
        for radix in [2, 10, 16] {
            let mut count = 0;
            for unit in 0..=u16::MAX {
                let n = char::from_u32(u32::from(unit)).and_then(|c| digit(c, radix));
                count += usize::from(n.is_some());
                data.push(n.map_or(255, |d| d as u8));
            }
            assert_eq!(
                count,
                match radix {
                    2 => 74,
                    10 => 370,
                    _ => 394,
                }
            );
        }
        if let Some(dir) = std::env::var_os("OXIDE_TIME_FIXTURES") {
            std::fs::write(std::path::Path::new(&dir).join("digits.bin"), data).unwrap();
        }
    }
}
