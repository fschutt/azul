//! Time, as the follow-up modules need it: the clock and the waiting behind a seam, and the one
//! reading of an ISO 8601 date.
//!
//! A module that waits (the registrar polls every 5 seconds, the name server wait asks every 30)
//! takes a [`Pace`]. The app passes [`SystemPace`]; a test passes a pace that only counts, so no
//! test sleeps.

use std::{
    sync::atomic::{AtomicI64, AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

/// The clock and the waiting.
pub trait Pace: Send + Sync {
    /// Waits `secs` seconds (the real one blocks, a test one moves its clock).
    fn sleep(&self, secs: u64);

    /// Seconds since 1970.
    fn now(&self) -> i64;
}

/// The real clock, and a real wait. Call it from a worker thread, never from a callback of the
/// window.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemPace;

impl Pace for SystemPace {
    fn sleep(&self, secs: u64) {
        std::thread::sleep(std::time::Duration::from_secs(secs));
    }

    fn now(&self) -> i64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
    }
}

/// A clock that moves only when somebody sleeps on it. For tests, and for a caller that wants to
/// replay a wait without waiting.
#[derive(Debug, Default)]
pub struct CountingPace {
    now: AtomicI64,
    slept: AtomicU64,
}

impl CountingPace {
    /// A clock that starts at `now`.
    #[must_use]
    pub fn at(now: i64) -> CountingPace {
        CountingPace { now: AtomicI64::new(now), slept: AtomicU64::new(0) }
    }

    /// The seconds slept so far.
    #[must_use]
    pub fn slept(&self) -> u64 {
        self.slept.load(Ordering::SeqCst)
    }
}

impl Pace for CountingPace {
    fn sleep(&self, secs: u64) {
        self.slept.fetch_add(secs, Ordering::SeqCst);
        self.now.fetch_add(i64::try_from(secs).unwrap_or(i64::MAX), Ordering::SeqCst);
    }

    fn now(&self) -> i64 {
        self.now.load(Ordering::SeqCst)
    }
}

/// Days from 1970-01-01 to a civil date (proleptic Gregorian).
#[must_use]
pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = (if year >= 0 { year } else { year - 399 }) / 400;
    let year_of_era = year - era * 400;
    let month_from_march = (month + 9) % 12;
    let day_of_year = (153 * month_from_march + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// `2026-10-27T10:00:00Z` (or only the date) as seconds since 1970, in UTC. A zone offset is
/// honoured (`+02:00`); fractions of a second are dropped. `None` for anything else.
#[must_use]
pub fn unix_from_iso(text: &str) -> Option<i64> {
    let text = text.trim();
    let date = text.get(..10)?;
    let mut parts = date.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    if !(1..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) || parts.next().is_some() {
        return None;
    }
    let mut seconds = days_from_civil(year, month, day).checked_mul(86_400)?;
    let rest = &text[10..];
    if rest.is_empty() {
        return Some(seconds);
    }
    let rest = rest.strip_prefix('T').or_else(|| rest.strip_prefix(' '))?;
    let clock = rest.get(..8)?;
    let mut hms = clock.split(':');
    let hour: i64 = hms.next()?.parse().ok()?;
    let minute: i64 = hms.next()?.parse().ok()?;
    let second: i64 = hms.next()?.parse().ok()?;
    if !(0..24).contains(&hour) || !(0..60).contains(&minute) || !(0..61).contains(&second) {
        return None;
    }
    seconds += hour * 3600 + minute * 60 + second;
    let zone = rest.get(8..)?.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    match zone {
        "" | "Z" | "z" => Some(seconds),
        _ => {
            let sign = match zone.as_bytes().first()? {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let digits: String = zone[1..].chars().filter(char::is_ascii_digit).collect();
            if digits.len() != 4 {
                return None;
            }
            let offset_hours: i64 = digits[..2].parse().ok()?;
            let offset_minutes: i64 = digits[2..].parse().ok()?;
            Some(seconds - sign * (offset_hours * 3600 + offset_minutes * 60))
        }
    }
}

/// Seconds since 1970 as `2026-10-27T10:00:00Z`.
#[must_use]
pub fn iso_from_unix(unix: i64) -> String {
    let days = unix.div_euclid(86_400);
    let secs = unix.rem_euclid(86_400);
    // civil from days (Howard Hinnant's algorithm)
    let z = days + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", secs / 3600, (secs % 3600) / 60, secs % 60)
}

#[cfg(test)]
#[path = "timing_test.rs"]
mod timing_test;
