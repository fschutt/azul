//! "Recently added": when AzContacts added a contact, kept in the contact's own vCard file as ONE
//! property, `X-AZLIN-ADDED:<UTC stamp>` (`20261202T101500Z`), the way `X-AZLIN-FAVORITE` keeps the
//! favourite flag. The data model does not change: the property is one of those a `Contact` keeps
//! and writes back unread (`Contact::extra`), so a program that does not know it (the Azlin Bridge's
//! CardDAV, another address book) round-trips it, and a merge keeps it.
//!
//! A contact without the property was never added by AzContacts' clock: it is not "recent". This
//! module is the plain part - the stamp, its reading, the 30 days - with no vCard and no window
//! (`recent_test.rs`); `ui.rs` reads and writes the property on a contact with it.

/// The name of the vCard property.
pub(crate) const PROPERTY: &str = "X-AZLIN-ADDED";

/// How many days a contact stays "recently added".
pub(crate) const RECENT_DAYS: u64 = 30;

const SECS_PER_DAY: u64 = 86_400;

/// The days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's `days_from_civil`).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The date of a day count since 1970-01-01 (Hinnant's `civil_from_days`): year, month, day.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (
        if month <= 2 { year + 1 } else { year },
        u32::try_from(month).unwrap_or(1),
        u32::try_from(day).unwrap_or(1),
    )
}

/// Whether `year` has a 29 February.
fn is_leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// How many days `month` of `year` has.
fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The stamp of `secs` since the epoch: `20261202T101500Z`.
#[must_use]
pub(crate) fn stamp(secs: u64) -> String {
    // always fits: a count of days is at most u64::MAX / 86_400
    let days = i64::try_from(secs / SECS_PER_DAY).unwrap_or(0);
    let rest = secs % SECS_PER_DAY;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// The seconds since the epoch a stamp names: `20261202T101500Z`, the same with separators
/// (`2026-12-02T10:15:00Z`) or without its zone, or a date alone (`20261202`, midnight). `None` for
/// text that is no date and for one before 1970.
#[must_use]
pub(crate) fn parse_stamp(text: &str) -> Option<u64> {
    let digits: String = text.trim().chars().filter(char::is_ascii_digit).collect();
    if digits.len() != 8 && digits.len() != 14 {
        return None;
    }
    let part = |range: core::ops::Range<usize>| -> Option<u32> { digits.get(range)?.parse().ok() };
    let year = i64::from(part(0..4)?);
    let (month, day) = (part(4..6)?, part(6..8)?);
    let (hour, minute, second) = if digits.len() == 14 {
        (part(8..10)?, part(10..12)?, part(12..14)?)
    } else {
        (0, 0, 0)
    };
    if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let secs = days * i64::try_from(SECS_PER_DAY).ok()? + i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second);
    u64::try_from(secs).ok()
}

/// Whether a contact added at `added` is "recently added" at `now`: within [`RECENT_DAYS`] days (a
/// date in the future, a clock that was set back, counts as recent too).
#[must_use]
pub(crate) fn is_recent(added: Option<u64>, now: u64) -> bool {
    added.is_some_and(|at| now.saturating_sub(at) <= RECENT_DAYS * SECS_PER_DAY)
}

#[cfg(test)]
#[path = "recent_test.rs"]
mod recent_test;
