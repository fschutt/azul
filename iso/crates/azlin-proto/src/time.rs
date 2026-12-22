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

/// The days of month `m` (1-12) of year `y`.
fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        _ => 0,
    }
}

/// Unix seconds of a civil date and time, when every field is in range: the month's own days
/// (February 31 is no day, not March 3), hours to 23, minutes to 59, seconds to 60 (a leap
/// second), years 0-9999 (no overflow, no wrap).
fn civil_seconds(y: i64, m: u32, d: u32, hh: u32, mm: u32, ss: u32) -> Option<i64> {
    let ok = (0..=9999).contains(&y)
        && (1..=12).contains(&m)
        && d >= 1
        && d <= days_in_month(y, m)
        && hh <= 23
        && mm <= 59
        && ss <= 60;
    ok.then(|| {
        days_from_civil(y, m, d) * 86_400
            + i64::from(hh) * 3600
            + i64::from(mm) * 60
            + i64::from(ss)
    })
}

/// The number `b` writes in decimal digits only.
fn decimal(b: &[u8]) -> Option<u32> {
    if b.is_empty() || b.len() > 9 || !b.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(b.iter().fold(0u32, |n, d| n * 10 + u32::from(d - b'0')))
}

/// Parses the SigV4 `YYYYMMDDTHHMMSSZ`, or an RFC 3339 time `YYYY-MM-DDTHH:MM:SS[.fff]` with its
/// zone - `Z`, an offset `+HH:MM` / `+HHMM` / `+HH` (applied: `03:00:00+02:00` is 01:00 UTC) or
/// none (UTC, as crt.sh writes) - into unix seconds. An impossible date or time, a field out of
/// range or anything after the zone is none (TESTREVIEW27 time.rs:160: it kept the first 14
/// digits, so an offset was dropped and `2026-02-31` read as March 3).
pub fn parse_iso(s: &str) -> Option<i64> {
    let b = s.trim().as_bytes();
    let at = |r: std::ops::Range<usize>| b.get(r).and_then(decimal);
    if b.len() == 16 && b[8] == b'T' && b[15] == b'Z' {
        let (y, m, d) = (at(0..4)?, at(4..6)?, at(6..8)?);
        return civil_seconds(i64::from(y), m, d, at(9..11)?, at(11..13)?, at(13..15)?);
    }
    if b.len() < 19
        || b[4] != b'-'
        || b[7] != b'-'
        || !matches!(b[10], b'T' | b't' | b' ')
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let local = civil_seconds(
        i64::from(at(0..4)?),
        at(5..7)?,
        at(8..10)?,
        at(11..13)?,
        at(14..16)?,
        at(17..19)?,
    )?;
    let mut rest = &b[19..];
    // a fraction of a second: its digits, then the zone
    if let Some(frac) = rest.strip_prefix(b".") {
        let n = frac.iter().take_while(|c| c.is_ascii_digit()).count();
        if n == 0 {
            return None;
        }
        rest = &frac[n..];
    }
    let offset = match rest {
        [] | [b'Z'] | [b'z'] => 0,
        [sign @ (b'+' | b'-'), zone @ ..] => {
            let (oh, om) = match zone {
                [h1, h2] => (decimal(&[*h1, *h2])?, 0),
                [h1, h2, m1, m2] | [h1, h2, b':', m1, m2] => {
                    (decimal(&[*h1, *h2])?, decimal(&[*m1, *m2])?)
                }
                _ => return None,
            };
            if oh > 23 || om > 59 {
                return None;
            }
            let secs = i64::from(oh) * 3600 + i64::from(om) * 60;
            if *sign == b'+' {
                secs
            } else {
                -secs
            }
        }
        _ => return None,
    };
    Some(local - offset)
}

/// Parses an IMF-fixdate (`Tue, 06 Oct 2026 03:00:00 GMT`); none for a field out of range (hour
/// 99, day 45 or 0, February 30), which before parsed - day 0 even underflowed (TESTREVIEW27
/// time.rs:160).
pub fn parse_http_date(s: &str) -> Option<i64> {
    let parts: Vec<&str> = s.split_whitespace().collect();
    if parts.len() < 5 {
        return None;
    }
    let d = decimal(parts[1].as_bytes())?;
    let m = MONTHS
        .iter()
        .position(|x| x.eq_ignore_ascii_case(parts[2]))? as u32
        + 1;
    let y = decimal(parts[3].as_bytes())?;
    let mut hms = parts[4].split(':');
    let mut field = || hms.next().and_then(|v| decimal(v.as_bytes()));
    let (hh, mm, ss) = (field()?, field()?, field()?);
    if hms.next().is_some() {
        return None;
    }
    civil_seconds(i64::from(y), m, d, hh, mm, ss)
}

/// Parses a duration like `30d`, `24h`, `15m`, `90s`, or plain seconds; none for one that does
/// not fit in seconds (ST-16: never a wrap or a panic).
pub fn parse_duration_secs(s: &str) -> Option<crate::units::Secs> {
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
    n.checked_mul(per).and_then(crate::units::Secs::from_i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ARCH27 K8 PATTERN (`P/time.rs:117`): an HTTP date's fields were unbounded, so a client's
    /// header with year 999999999999 or hour 99 overflowed the arithmetic (a panic in a debug
    /// build, a wrapped time in a release one). Out of range is no date.
    #[test]
    fn k8_an_http_date_with_a_field_out_of_range_is_no_date() {
        assert_eq!(
            parse_http_date("Tue, 06 Oct 2026 03:00:00 GMT"),
            Some(1_791_255_600)
        );
        for bad in [
            "Tue, 06 Oct 999999999999 03:00:00 GMT",
            "Tue, 06 Oct -99999999999 03:00:00 GMT",
            "Tue, 40 Oct 2026 03:00:00 GMT",
            "Tue, 06 Oct 2026 99:00:00 GMT",
            "Tue, 06 Oct 2026 03:61:00 GMT",
            "Tue, 06 Oct 2026 03:00:9223372036854775807 GMT",
        ] {
            assert_eq!(parse_http_date(bad), None, "{bad}");
        }
    }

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
        let secs = |s| parse_duration_secs(s).map(crate::units::Secs::get);
        assert_eq!(secs("30d"), Some(2_592_000));
        assert_eq!(secs("2w"), Some(1_209_600));
        assert_eq!(secs("90"), Some(90));
        // ST-16 (n30): too long for seconds is no duration, never a wrap or a panic
        assert_eq!(parse_duration_secs("9999999999999999w"), None);
        assert_eq!(parse_duration_secs("9223372036854775807m"), None);
        assert_eq!(secs("9223372036854775807"), Some(i64::MAX as u64));
    }

    /// TESTREVIEW27 (time.rs:160): a zone's offset is taken off, and a date the calendar does not
    /// have is none - a webhook's `created_at` in a provider's local time is when it happened.
    #[test]
    fn an_offset_is_taken_off_and_a_date_the_calendar_lacks_is_none() {
        let utc = parse_iso("2026-10-06T01:00:00Z").expect("utc");
        for local in [
            "2026-10-06T03:00:00+02:00",
            "2026-10-06T03:00:00.000+0200",
            "2026-10-06T03:00:00+02",
            "2026-10-05T22:00:00-03:00",
            "2026-10-06t01:00:00z",
        ] {
            assert_eq!(parse_iso(local), Some(utc), "{local}");
        }
        // dLocal's form, offset zero; the SigV4 basic form
        assert_eq!(
            parse_iso("2018-02-15T15:14:52.000+0000"),
            parse_iso("2018-02-15T15:14:52Z")
        );
        assert_eq!(parse_iso("20261006T030000Z"), Some(1_791_255_600));
        assert_eq!(
            parse_iso("2026-10-06T03:00:00"),
            Some(1_791_255_600),
            "no zone: UTC"
        );
        for bad in [
            "2026-02-31T00:00:00Z",
            "2026-02-29T00:00:00Z",
            "2026-04-31T00:00:00Z",
            "2026-10-06T03:00:00+24:00",
            "2026-10-06T03:00:00+02:60",
            "2026-10-06T03:00:00+2",
            "2026-10-06T03:00:00+02:0x",
        ] {
            assert_eq!(parse_iso(bad), None, "{bad}");
        }
        assert!(
            parse_iso("2028-02-29T00:00:00Z").is_some(),
            "a leap year's day"
        );
        assert!(parse_iso("2000-02-29T00:00:00Z").is_some(), "400 years");
        assert!(parse_iso("1900-02-29T00:00:00Z").is_none(), "100 years");
    }

    /// TESTREVIEW27 (time.rs:160): an offset is applied, the forms the callers read parse
    /// (crt.sh without a zone, dLocal's `+0000`, S3's milliseconds, SigV4's basic form), and an
    /// impossible date or time is none - never a neighbouring day, never a panic.
    #[test]
    fn an_offset_is_applied_and_an_impossible_time_is_none() {
        let t = 1_791_255_600; // 2026-10-06T03:00:00Z
        for s in [
            "2026-10-06T03:00:00Z",
            "2026-10-06T03:00:00z",
            "2026-10-06T03:00:00.000Z",
            "2026-10-06T03:00:00.123456789Z",
            "2026-10-06T03:00:00",
            "2026-10-06 03:00:00",
            "2026-10-06T05:00:00+02:00",
            "2026-10-06T05:00:00+0200",
            "2026-10-06T05:00:00+02",
            "2026-10-05T23:30:00-03:30",
            "2026-10-06T03:00:00.000+0000",
            "20261006T030000Z",
            " 2026-10-06T03:00:00Z ",
        ] {
            assert_eq!(parse_iso(s), Some(t), "{s}");
        }
        assert_eq!(
            parse_iso("2024-02-29T00:00:00Z"),
            Some(1_709_164_800),
            "a leap day"
        );
        for s in [
            "2026-02-31T00:00:00Z",
            "2026-02-29T00:00:00Z",
            "2026-04-31T00:00:00Z",
            "2026-13-01T00:00:00Z",
            "2026-00-10T00:00:00Z",
            "2026-10-00T00:00:00Z",
            "2026-10-06T24:00:00Z",
            "2026-10-06T03:60:00Z",
            "2026-10-06T03:00:61Z",
            "2026-10-06T03:00:00+24:00",
            "2026-10-06T03:00:00+02:60",
            "2026-10-06T03:00:00+2",
            "2026-10-06T03:00:00.Z",
            "2026-10-06T03:00:00Zjunk",
            "2026-10-06X03:00:00Z",
            "2026/10/06T03:00:00Z",
            "20261306T030000Z",
            "20260231T030000Z",
            "2026-10-06",
            "",
        ] {
            assert_eq!(parse_iso(s), None, "{s:?}");
        }
    }

    /// TESTREVIEW27 (time.rs:160): an IMF-fixdate with a field out of range is none; day 00
    /// underflowed in `days_from_civil` before (a panic in a debug build).
    #[test]
    fn an_impossible_http_date_is_none() {
        assert_eq!(
            parse_http_date("Tue, 06 Oct 2026 03:00:00 GMT"),
            Some(1_791_255_600)
        );
        for s in [
            "Tue, 00 Oct 2026 03:00:00 GMT",
            "Tue, 45 Oct 2026 03:00:00 GMT",
            "Mon, 30 Feb 2026 03:00:00 GMT",
            "Tue, 06 Oct 2026 99:00:00 GMT",
            "Tue, 06 Oct 2026 03:99:00 GMT",
            "Tue, 06 Oct 2026 03:00:99 GMT",
            "Tue, 06 Oct 2026 03:00 GMT",
            "Tue, 06 Oct 2026 03:00:00:00 GMT",
            "Tue, -6 Oct 2026 03:00:00 GMT",
            "Tue, 06 Oct 99999999999 03:00:00 GMT",
            "Tue, 06 Foo 2026 03:00:00 GMT",
        ] {
            assert_eq!(parse_http_date(s), None, "{s:?}");
        }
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
