//! Time and size as text, with no clock and no time zone: seconds since 1970 in UTC.

/// Days since 1970-01-01 of a civil date (proleptic Gregorian; Howard Hinnant's algorithm).
#[must_use]
pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = (if y >= 0 { y } else { y - 399 }) / 400;
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date (year, month, day) of a day count since 1970-01-01.
#[must_use]
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = u32::try_from(doy - (153 * mp + 2) / 5 + 1).unwrap_or(1);
    let month = u32::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).unwrap_or(1);
    (if month <= 2 { y + 1 } else { y }, month, day)
}

/// The parts of a time: (year, month, day, hour, minute, second).
#[must_use]
pub fn parts(seconds: u64) -> (i64, u32, u32, u32, u32, u32) {
    let secs = i64::try_from(seconds).unwrap_or(i64::MAX / 2);
    let days = secs.div_euclid(86_400);
    let rest = u32::try_from(secs.rem_euclid(86_400)).unwrap_or(0);
    let (y, m, d) = civil_from_days(days);
    (y, m, d, rest / 3600, rest % 3600 / 60, rest % 60)
}

/// `2026-12-09 03:15:00` (UTC).
#[must_use]
pub fn utc(seconds: u64) -> String {
    let (y, mo, d, h, mi, s) = parts(seconds);
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}")
}

/// `20261209T031500Z`: the stamp in the name of a backup. It sorts as time does.
#[must_use]
pub fn stamp(seconds: u64) -> String {
    let (y, mo, d, h, mi, s) = parts(seconds);
    format!("{y:04}{mo:02}{d:02}T{h:02}{mi:02}{s:02}Z")
}

/// The seconds of a stamp made by [`stamp`], or `None` for any other text.
#[must_use]
pub fn parse_stamp(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    if bytes.len() != 16 || bytes.get(8) != Some(&b'T') || bytes.get(15) != Some(&b'Z') {
        return None;
    }
    let number = |from: usize, to: usize| -> Option<u32> {
        let slice = text.get(from..to)?;
        if !slice.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        slice.parse().ok()
    };
    let year = i64::from(number(0, 4)?);
    let (month, day) = (number(4, 6)?, number(6, 8)?);
    let (hour, minute, second) = (number(9, 11)?, number(11, 13)?, number(13, 15)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let total = days * 86_400 + i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second);
    u64::try_from(total).ok()
}

/// A moment as a person writes it, in UTC: `2026-12-21` (the end of that day), `2026-12-21T14:30`,
/// `2026-12-21 14:30:05`, with or without a `Z`, or a stamp as in the name of a backup.
#[must_use]
pub fn parse_moment(text: &str) -> Option<u64> {
    if let Some(at) = parse_stamp(text) {
        return Some(at);
    }
    let text = text.strip_suffix('Z').unwrap_or(text);
    let (date, time) = match text.split_once(['T', ' ']) {
        Some((date, time)) => (date, time),
        None => (text, "23:59:59"),
    };
    let time = if time.len() == 5 { format!("{time}:00") } else { time.to_string() };
    let (d, t) = (date.as_bytes(), time.as_bytes());
    if d.len() != 10 || t.len() != 8 || d.get(4) != Some(&b'-') || d.get(7) != Some(&b'-') || t.get(2) != Some(&b':') || t.get(5) != Some(&b':') {
        return None;
    }
    let at = parse_stamp(&format!("{}T{}Z", date.replace('-', ""), time.replace(':', "")))?;
    // A day that does not exist (February 30) does not come back the same.
    utc(at).starts_with(date).then_some(at)
}

/// `1.5 MiB`, `812 B`: bytes for people.
#[must_use]
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["KiB", "MiB", "GiB", "TiB", "PiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS.get(unit).copied().unwrap_or("PiB"))
}

/// `3.2 s`, `4 min 5 s`, `2 h 3 min`: a duration for people.
#[must_use]
pub fn duration(seconds: f64) -> String {
    if seconds < 60.0 {
        return format!("{seconds:.1} s");
    }
    let whole = seconds as u64;
    if whole < 3600 {
        return format!("{} min {} s", whole / 60, whole % 60);
    }
    format!("{} h {} min", whole / 3600, whole % 3600 / 60)
}
