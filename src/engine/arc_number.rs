//! Decimal inputs to StringMap.getFloat and logic constants share Arc's
//! numeric conventions. Combining digits before the division matters for
//! a saved clock exactly halfway between two consecutive floats.

fn integer(s: &str) -> Option<i64> {
    s.parse().ok().filter(|&v| v != i64::MIN)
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
    let precision = fraction.len().min(18);
    let (digits, extra) = fraction.split_at_checked(precision)?;
    if !extra.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let tail = integer(digits).filter(|&v| v >= 0)?;
    let scale = 10_i64.pow(precision as u32);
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
