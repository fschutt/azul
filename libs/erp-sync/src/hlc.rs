//! The hybrid logical clock of a change (design section 7.3): the wall time of the device in
//! milliseconds, a counter for changes of the same millisecond, and the id of the device. The three
//! together are a total order: the later clock wins a row.
//!
//! In a change file the clock is one text, `2026-12-12T09:14:03.120Z-0007-d-7f3a`: the UTC time to
//! the millisecond, the counter with at least four digits, and the device id. This file writes and
//! reads that text. It needs no date crate: the civil date from the day count is the well-known
//! integer algorithm.
//!
//! lane L4: owns this file. It adds the clock's rules (a tick for a local change, a merge with a
//! clock that arrives) on top of the format, and keeps the type and the text.

use std::fmt;

use crate::limits::MAX_DEVICE_ID_BYTES;

/// The latest wall time the text can write: 9999-12-31T23:59:59.999Z.
pub const MAX_WALL_MS: u64 = 253_402_300_799_999;

const MS_PER_DAY: u64 = 86_400_000;

/// A hybrid logical clock. The fields are compared in the order they are written, so the derived
/// order is the total order.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hlc {
    /// The wall time of the device, in milliseconds since the Unix epoch.
    pub wall_ms: u64,
    /// The count of changes of the same millisecond.
    pub counter: u32,
    /// The device that made the change.
    pub device: String,
}

impl Hlc {
    /// The clock of this wall time, counter and device.
    #[must_use]
    pub fn new(wall_ms: u64, counter: u32, device: &str) -> Hlc {
        Hlc { wall_ms, counter, device: device.to_string() }
    }

    /// The clock as the text a change file holds. A wall time past [`MAX_WALL_MS`] is written as
    /// [`MAX_WALL_MS`].
    #[must_use]
    pub fn to_text(&self) -> String {
        let ms = self.wall_ms.min(MAX_WALL_MS);
        let days = i64::try_from(ms / MS_PER_DAY).unwrap_or(0);
        let (year, month, day) = civil_from_days(days);
        let rest = ms % MS_PER_DAY;
        let (hour, minute, second, milli) = (rest / 3_600_000, rest / 60_000 % 60, rest / 1_000 % 60, rest % 1_000);
        format!(
            "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{milli:03}Z-{:04}-{}",
            self.counter, self.device
        )
    }

    /// The clock of a text [`Hlc::to_text`] wrote.
    ///
    /// # Errors
    ///
    /// The reason, as a sentence: the shape, a date that does not exist, a counter that is no
    /// number, a device id that is not valid.
    pub fn parse(text: &str) -> Result<Hlc, String> {
        let shown: String = text.chars().take(80).collect();
        let bad = || {
            format!("`{shown}` is not a clock of the form 2026-12-12T09:14:03.120Z-0007-device")
        };
        let stamp = text.get(..24).ok_or_else(bad)?;
        let rest = text.get(24..).and_then(|rest| rest.strip_prefix('-')).ok_or_else(bad)?;
        let (counter, device) = rest.split_once('-').ok_or_else(bad)?;
        if counter.is_empty() || counter.len() > 10 || !counter.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad());
        }
        let counter: u32 = counter.parse().map_err(|_| bad())?;
        if !valid_device_id(device) {
            return Err(bad());
        }
        let wall_ms = wall_ms_of(stamp).ok_or_else(bad)?;
        Ok(Hlc { wall_ms, counter, device: device.to_string() })
    }
}

impl fmt::Display for Hlc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_text())
    }
}

/// Whether `id` is a device id: 1 to [`MAX_DEVICE_ID_BYTES`] bytes of ASCII letters, digits, `-` and
/// `_`. The id becomes a folder name, so it can hold no separator and no dot.
#[must_use]
pub fn valid_device_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_DEVICE_ID_BYTES && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The civil date of a day count from 1970-01-01 (proleptic Gregorian calendar).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
    let month = if month_from_march < 10 { month_from_march + 3 } else { month_from_march - 9 };
    (if month <= 2 { year + 1 } else { year }, u32::try_from(month).unwrap_or(1), u32::try_from(day).unwrap_or(1))
}

/// The day count from 1970-01-01 of a civil date (proleptic Gregorian calendar).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let month_from_march = (i64::from(month) + 9) % 12;
    let day_of_year = (153 * month_from_march + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The wall time of `YYYY-MM-DDTHH:MM:SS.mmmZ`, or `None` for a text of another shape, a date that
/// does not exist, or a time before 1970.
fn wall_ms_of(stamp: &str) -> Option<u64> {
    let shape = stamp.len() == 24
        && stamp.bytes().enumerate().all(|(i, c)| match i {
            4 | 7 => c == b'-',
            10 => c == b'T',
            13 | 16 => c == b':',
            19 => c == b'.',
            23 => c == b'Z',
            _ => c.is_ascii_digit(),
        });
    if !shape {
        return None;
    }
    let number = |from: usize, to: usize| -> Option<u64> { stamp.get(from..to)?.parse::<u64>().ok() };
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second, milli) = (number(11, 13)?, number(14, 16)?, number(17, 19)?, number(20, 23)?);
    if year < 1970 || !(1..=12).contains(&month) || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let (year, month, day) = (i64::try_from(year).ok()?, u32::try_from(month).ok()?, u32::try_from(day).ok()?);
    let days = days_from_civil(year, month, day);
    // A day the month does not have (the 31st of April) rolls over into the next month: the date
    // must come back as it went in.
    if civil_from_days(days) != (year, month, day) {
        return None;
    }
    let days = u64::try_from(days).ok()?;
    Some(days * MS_PER_DAY + hour * 3_600_000 + minute * 60_000 + second * 1_000 + milli)
}

#[cfg(test)]
#[path = "hlc_test.rs"]
mod hlc_test;
