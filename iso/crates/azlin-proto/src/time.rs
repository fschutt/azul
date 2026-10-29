//! Calendar arithmetic without a time crate: unix seconds to and from the formats S3 and the API use.
//! Everything is UTC. The one clock read ([`unix_now`]) is native only: on wasm the Workers pass
//! the time in.

/// Unix seconds now, from the system clock (0 for a clock before 1970); the one clock read the
/// node, `ctl` and the client share (REVIEW-AZCTL-2026-10 D3).
#[cfg(not(target_family = "wasm"))]
pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Days since 1970-01-01 from a civil date.
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let mp = if m > 2 { m - 3 } else { m + 9 } as u64;
    let doy = (153 * mp + 2) / 5 + d as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

/// `(year, month, day, hour, minute, second)` of a unix time.
pub fn parts(unix: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = unix.div_euclid(86_400);
    let secs = unix.rem_euclid(86_400) as u32;
    let (y, m, d) = civil_from_days(days);
    (y, m, d, secs / 3600, (secs / 60) % 60, secs % 60)
}

/// `2026-10-06T03:00:00Z`.
pub fn rfc3339(unix: i64) -> String {
    let (y, m, d, hh, mm, ss) = parts(unix);
    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

/// `2026-10-06T03:00:00.000Z`, the form S3 uses in XML listings.
pub fn rfc3339_millis(unix: i64) -> String {
    let (y, m, d, hh, mm, ss) = parts(unix);
    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}.000Z")
}

/// `20261006T030000Z`, the SigV4 `x-amz-date`.
pub fn amz_date(unix: i64) -> String {
    let (y, m, d, hh, mm, ss) = parts(unix);
    format!("{y:04}{m:02}{d:02}T{hh:02}{mm:02}{ss:02}Z")
}

/// The start (00:00:00 UTC) of the day of `unix`: the only time the token server keeps where a
/// value could line up with a payment (D37, AZLINSEC17 F3).
pub fn day_start(unix: i64) -> i64 {
    unix.div_euclid(86_400) * 86_400
}

/// `2026-10-06`.
pub fn ymd(unix: i64) -> String {
    let (y, m, d, ..) = parts(unix);
    format!("{y:04}-{m:02}-{d:02}")
}

const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `Tue, 06 Oct 2026 03:00:00 GMT` (RFC 7231 IMF-fixdate; `Last-Modified`).
pub fn http_date(unix: i64) -> String {
    let (y, m, d, hh, mm, ss) = parts(unix);
    let wd = WEEKDAYS[unix.div_euclid(86_400).rem_euclid(7) as usize];
    format!(
        "{wd}, {d:02} {} {y:04} {hh:02}:{mm:02}:{ss:02} GMT",
        MONTHS[(m - 1) as usize]
    )
}

/// Parses `YYYYMMDDTHHMMSSZ` or `YYYY-MM-DDTHH:MM:SS[.fff]Z` into unix seconds.
pub fn parse_iso(s: &str) -> Option<i64> {
    let digits: Vec<u32> = s
        .chars()
        .filter(|c| c.is_ascii_digit())
        .map(|c| c as u32 - '0' as u32)
        .collect();
    if digits.len() < 14 {
        return None;
    }
    let num = |a: usize, b: usize| {
        digits[a..b]
            .iter()
            .fold(0i64, |acc, d| acc * 10 + *d as i64)
    };
    let (y, m, d) = (num(0, 4), num(4, 6) as u32, num(6, 8) as u32);
    let (hh, mm, ss) = (num(8, 10), num(10, 12), num(12, 14));
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    Some(days_from_civil(y, m, d) * 86_400 + hh * 3600 + mm * 60 + ss)
}

/// Parses an IMF-fixdate (`Tue, 06 Oct 2026 03:00:00 GMT`).
pub fn parse_http_date(s: &str) -> Option<i64> {
    let parts: Vec<&str> = s.split_whitespace().collect();
    if parts.len() < 5 {
        return None;
    }
    let d: u32 = parts[1].parse().ok()?;
    let m = MONTHS
        .iter()
        .position(|x| x.eq_ignore_ascii_case(parts[2]))? as u32
        + 1;
    let y: i64 = parts[3].parse().ok()?;
    let mut hms = parts[4].split(':');
    let hh: i64 = hms.next()?.parse().ok()?;
    let mm: i64 = hms.next()?.parse().ok()?;
    let ss: i64 = hms.next()?.parse().ok()?;
    Some(days_from_civil(y, m, d) * 86_400 + hh * 3600 + mm * 60 + ss)
}

/// Parses a duration like `30d`, `24h`, `15m`, `90s`, or plain seconds; none for one that does
/// not fit in seconds (ST-16: never a wrap or a panic).
pub fn parse_duration_secs(s: &str) -> Option<i64> {
    let s = s.trim();
    let (num, unit) = match s.char_indices().find(|(_, c)| !c.is_ascii_digit()) {
        Some((i, _)) => s.split_at(i),
        None => (s, "s"),
    };
    let n: i64 = num.parse().ok()?;
    let per: i64 = match unit.trim() {
        "s" | "" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        "w" => 7 * 86_400,
        _ => return None,
    };
    n.checked_mul(per)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        for unix in [0, 951_782_400, 1_791_255_600, 4_102_444_799, -86_400] {
            assert_eq!(parse_iso(&rfc3339(unix)), Some(unix));
            assert_eq!(parse_iso(&amz_date(unix)), Some(unix));
            assert_eq!(parse_http_date(&http_date(unix)), Some(unix));
        }
        assert_eq!(rfc3339(1_791_255_600), "2026-10-06T03:00:00Z");
        assert_eq!(http_date(1_791_255_600), "Tue, 06 Oct 2026 03:00:00 GMT");
        assert_eq!(rfc3339(1_767_225_600), "2026-01-01T00:00:00Z");
        assert_eq!(parse_duration_secs("30d"), Some(2_592_000));
        assert_eq!(parse_duration_secs("2w"), Some(1_209_600));
        assert_eq!(parse_duration_secs("90"), Some(90));
        // ST-16 (n30): too long for seconds is no duration, never a wrap or a panic
        assert_eq!(parse_duration_secs("9999999999999999w"), None);
        assert_eq!(parse_duration_secs("9223372036854775807m"), None);
        assert_eq!(parse_duration_secs("9223372036854775807"), Some(i64::MAX));
    }

    #[test]
    fn a_day_start_is_midnight_utc_of_the_same_day() {
        assert_eq!(
            day_start(1_791_255_600),
            1_791_244_800,
            "2026-10-06T03:00:00Z"
        );
        assert_eq!(rfc3339(day_start(1_791_255_600)), "2026-10-06T00:00:00Z");
        assert_eq!(day_start(1_791_244_800), 1_791_244_800, "midnight stays");
        assert_eq!(
            day_start(1_791_331_199),
            1_791_244_800,
            "the last second of the day"
        );
        assert_eq!(day_start(-1), -86_400, "before 1970");
    }
}
