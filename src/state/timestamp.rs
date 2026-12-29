use std::time::{SystemTime, UNIX_EPOCH};

/// Use UTC across platforms and limit the calendar to four-digit years.
pub(crate) fn stamp(time: SystemTime) -> String {
    render(time, '_', '-')
}

pub(crate) fn log_time(time: SystemTime) -> String {
    render(time, ' ', ':')
}

fn render(time: SystemTime, join: char, separator: char) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .min(253_402_300_799);
    let mut days = seconds / 86400;
    let mut year = 1970 + 400 * (days / 146097);
    days %= 146097;
    let feb = loop {
        let leap =
            year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
        let extra = u64::from(leap);
        if days < 365 + extra {
            break 28 + extra;
        }
        days -= 365 + extra;
        year += 1;
    };
    let mut month = 1;
    for length in [31, feb, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < length {
            break;
        }
        month += 1;
        days -= length;
    }
    format!(
        "{month:02}-{:02}-{year}{join}{:02}{separator}{:02}{separator}{:02}",
        days + 1,
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    )
}
