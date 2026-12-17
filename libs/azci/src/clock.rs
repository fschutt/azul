//! The clock of this machine and the calendar that reads it: the time since 1970 in seconds, milliseconds and nanoseconds, the
//! date of a day or of a time, and the text of a span of milliseconds.

use std::time::{SystemTime, UNIX_EPOCH};

/// The seconds since 1970 by the clock of this machine; 0 when the clock reads a date up to 1969.
pub fn now_s() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The milliseconds since 1970 by the clock of this machine; 0 when the clock reads a date up to 1969.
pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// The nanoseconds since 1970 by the clock of this machine; 0 when the clock reads a date up to 1969.
pub fn now_ns() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos())
}

/// Milliseconds as seconds with one decimal: `4.2 s`.
pub fn seconds(ms: u64) -> String {
    format!("{:.1} s", ms as f64 / 1000.0)
}

/// A span as a person says it: seconds under two minutes, minutes (cut down) under two hours, hours under two days, then days:
/// `45 s`, `12 min`, `5 h`, `3 days`.
pub fn span(seconds: u64) -> String {
    match seconds {
        0..=119 => format!("{seconds} s"),
        120..=7_199 => format!("{} min", seconds / 60),
        7_200..=172_799 => format!("{} h", seconds / 3600),
        _ => format!("{} days", seconds / 86_400),
    }
}

/// How long ago something was, from the seconds that lie between: `4 min ago`.
pub fn ago(seconds: u64) -> String {
    format!("{} ago", span(seconds))
}

/// Days since 1970 as `(year, month, day)`, after Howard Hinnant's `civil_from_days`.
pub fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = u32::try_from(doy - (153 * mp + 2) / 5 + 1).unwrap_or(1);
    let month = u32::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).unwrap_or(1);
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// The date and time of `ms` since 1970 as `YYYY-MM-DDTHH:MM:SSZ`.
pub fn iso_time(ms: u64) -> String {
    let secs = ms / 1000;
    let (year, month, day) = civil(i64::try_from(secs / 86_400).unwrap_or(0));
    let rest = secs % 86_400;
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", rest / 3600, rest % 3600 / 60, rest % 60)
}

/// A span of time as `90s`, `30m`, `2h`, `1d` (the days only when `days`) or a bare number of seconds, in seconds; a count that is too
/// big stops at `u64::MAX`. The text of anything else gives `None`, and the caller words the error and sets its own range.
pub fn parse_span(text: &str, days: bool) -> Option<u64> {
    let (digits, unit) = match text.chars().last()? {
        c if c.is_ascii_digit() => (text, 1u64),
        's' => (&text[..text.len() - 1], 1),
        'm' => (&text[..text.len() - 1], 60),
        'h' => (&text[..text.len() - 1], 3600),
        'd' if days => (&text[..text.len() - 1], 86_400),
        _ => return None,
    };
    Some(digits.parse::<u64>().ok()?.saturating_mul(unit))
}

#[cfg(test)]
#[path = "clock_test.rs"]
mod tests;
