//! Dates the forges send: ISO 8601 (`2026-12-09T14:25:03Z`, `2026-12-09T15:25:03.123+01:00`) as
//! UTC milliseconds since 1970, and the other way round for the files this crate writes. No clock
//! is read here, and no crate is needed: the calendar arithmetic is the standard civil-date
//! algorithm.

/// UTC milliseconds of an ISO 8601 date-time with a `Z` or `+hh:mm` / `-hh:mm` offset. A bare date
/// (`2026-12-09`) is midnight UTC. `None` for anything else.
#[must_use]
pub fn parse_iso8601_ms(text: &str) -> Option<i64> {
    let text = text.trim();
    let (date, time) = match text.split_once(['T', 't', ' ']) {
        Some((date, time)) => (date, Some(time)),
        None => (text, None),
    };
    let mut parts = date.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=days_in_month(year, month)).contains(&day) {
        return None;
    }
    let mut seconds = days_from_civil(year, month, day).checked_mul(86_400)?;
    let mut millis = 0i64;
    if let Some(time) = time {
        let (clock, offset) = split_offset(time)?;
        let mut fields = clock.split(':');
        let hour: i64 = fields.next()?.parse().ok()?;
        let minute: i64 = fields.next()?.parse().ok()?;
        let second_field = fields.next().unwrap_or("0");
        if fields.next().is_some() {
            return None;
        }
        let (whole, fraction) = match second_field.split_once('.') {
            Some((whole, fraction)) => (whole, Some(fraction)),
            None => (second_field, None),
        };
        let second: i64 = whole.parse().ok()?;
        if !(0..24).contains(&hour) || !(0..60).contains(&minute) || !(0..=60).contains(&second) {
            return None;
        }
        if let Some(fraction) = fraction {
            if fraction.is_empty() || !fraction.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            // Milliseconds: the first three digits, padded.
            let mut digits: String = fraction.chars().take(3).collect();
            while digits.len() < 3 {
                digits.push('0');
            }
            millis = digits.parse().ok()?;
        }
        seconds = seconds
            .checked_add(hour * 3600 + minute * 60 + second)?
            .checked_sub(offset)?;
    }
    seconds.checked_mul(1000)?.checked_add(millis)
}

/// The clock part and the offset in seconds (`Z` is 0).
fn split_offset(time: &str) -> Option<(&str, i64)> {
    if let Some(clock) = time.strip_suffix(['Z', 'z']) {
        return Some((clock, 0));
    }
    // A `+` or `-` after the first character starts the offset.
    let at = time
        .char_indices()
        .skip(1)
        .find(|(_, c)| *c == '+' || *c == '-')
        .map(|(i, _)| i);
    let Some(at) = at else {
        // No offset: UTC, as GitLab's dates without one are.
        return Some((time, 0));
    };
    let (clock, offset) = time.split_at(at);
    let sign = if offset.starts_with('-') { -1 } else { 1 };
    let digits = offset.get(1..)?;
    let (hh, mm) = match digits.split_once(':') {
        Some((hh, mm)) => (hh, mm),
        None if digits.len() == 4 => (digits.get(..2)?, digits.get(2..)?),
        None if digits.len() == 2 => (digits, "0"),
        None => return None,
    };
    let hh: i64 = hh.parse().ok()?;
    let mm: i64 = mm.parse().ok()?;
    if hh > 23 || mm > 59 {
        return None;
    }
    Some((clock, sign * (hh * 3600 + mm * 60)))
}

fn is_leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if is_leap(year) => 29,
        _ => 28,
    }
}

/// Days from 1970-01-01 to the civil date (proleptic Gregorian).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date of a day count since 1970-01-01.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// The UTC year, month (1 to 12) and day (1 to 31) of a time in milliseconds.
#[must_use]
pub fn civil_date(ms: i64) -> (i64, u32, u32) {
    let (year, month, day) = civil_from_days(ms.div_euclid(86_400_000));
    (year, u32::try_from(month).unwrap_or(1), u32::try_from(day).unwrap_or(1))
}

/// `2026-12-09T14:25:03.123Z` for UTC milliseconds.
#[must_use]
pub fn format_iso8601_ms(ms: i64) -> String {
    let seconds = ms.div_euclid(1000);
    let millis = ms.rem_euclid(1000);
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        rest / 3600,
        (rest % 3600) / 60,
        rest % 60
    )
}

/// The time of day `HH:MM` of `ms`, `offset_minutes` east of UTC: "continues at 14:20".
#[must_use]
pub fn clock_text(ms: i64, offset_minutes: i32) -> String {
    let minutes = ms
        .div_euclid(60_000)
        .saturating_add(i64::from(offset_minutes))
        .rem_euclid(24 * 60);
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

#[cfg(test)]
#[path = "time_test.rs"]
mod time_test;
