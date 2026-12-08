//! How times and durations read in AzClock: the stopwatch's `00:04:17.36`,
//! a lap's `00:51.12`, the timer's `05:48`, the footer's "in 15 h 58 min",
//! a city's "+7 h".

use azul_appkit::l10n::{t, t_args, Arg};

/// The stopwatch's big text: hours, minutes, seconds and hundredths
/// (`00:04:17.36`), always with the hours.
#[must_use]
pub fn stopwatch(ms: i64) -> String {
    let (h, m, sec, cs) = parts(ms);
    format!("{h:02}:{m:02}:{sec:02}.{cs:02}")
}

/// Hours, minutes, seconds and hundredths of `ms` (negative counts as 0).
fn parts(ms: i64) -> (i64, i64, i64, i64) {
    let ms = ms.max(0);
    let cs = (ms / 10) % 100;
    let total_s = ms / 1000;
    (total_s / 3600, (total_s / 60) % 60, total_s % 60, cs)
}

/// A lap or a lap's total: `00:51.12`; with hours once there are some
/// (`1:02:03.45`).
#[must_use]
pub fn lap(ms: i64) -> String {
    let (h, m, sec, cs) = parts(ms);
    if h > 0 {
        format!("{h}:{m:02}:{sec:02}.{cs:02}")
    } else {
        format!("{m:02}:{sec:02}.{cs:02}")
    }
}

/// A timer's time left: whole seconds, rounded UP (it shows `00:00` only
/// when it is done): `05:48`, `1:05:48`.
#[must_use]
pub fn countdown(ms: i64) -> String {
    let total_s = (ms.max(0) + 999) / 1000;
    let (h, m, sec) = (total_s / 3600, (total_s / 60) % 60, total_s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{sec:02}")
    } else {
        format!("{m:02}:{sec:02}")
    }
}

/// A time of day: `06:30` (24 h) or `6:30 AM` (12 h).
#[must_use]
pub fn clock(hour: u32, minute: u32, twelve_hour: bool) -> String {
    match clock_parts(hour, minute, twelve_hour) {
        (time, Some(half)) => format!("{time} {half}"),
        (time, None) => time,
    }
}

/// A time of day in the two parts the big clock sets apart: `06:30` and nothing (24 h), or `6:30`
/// and `AM` / `PM` (12 h), which the clock sets small beside the time.
#[must_use]
pub fn clock_parts(hour: u32, minute: u32, twelve_hour: bool) -> (String, Option<&'static str>) {
    let (hour, minute) = (hour % 24, minute % 60);
    if twelve_hour {
        let h12 = match hour % 12 {
            0 => 12,
            h => h,
        };
        let half = if hour < 12 { "AM" } else { "PM" };
        (format!("{h12}:{minute:02}"), Some(half))
    } else {
        (format!("{hour:02}:{minute:02}"), None)
    }
}

/// How long until something: "less than a minute", "3 min", "15 h 58 min",
/// "1 day 2 h", "3 days" (in the window's language; German says it after "in": "3 Tagen").
#[must_use]
pub fn until(ms: i64) -> String {
    let total_min = ms.max(0) / 60_000;
    if total_min == 0 {
        return t("azclock-less-than-minute");
    }
    let (days, hours, mins) = (total_min / 1440, (total_min / 60) % 24, total_min % 60);
    if days > 0 {
        if hours > 0 {
            t_args("azclock-span-days-h", &[("days", Arg::from(days)), ("h", Arg::from(hours.to_string()))])
        } else {
            t_args("azclock-span-days", &[("days", Arg::from(days))])
        }
    } else if hours > 0 {
        if mins > 0 {
            span_h_min(hours, mins)
        } else {
            span_h(hours)
        }
    } else {
        span_min(mins)
    }
}

/// "15 min" (German "15 Min.").
fn span_min(minutes: impl ToString) -> String {
    t_args("azclock-span-min", &[("min", Arg::from(minutes.to_string()))])
}

/// "2 h" (German "2 Std.").
fn span_h(hours: impl ToString) -> String {
    t_args("azclock-span-h", &[("h", Arg::from(hours.to_string()))])
}

/// "1 h 30 min" (German "1 Std. 30 Min.").
fn span_h_min(hours: impl ToString, minutes: impl ToString) -> String {
    t_args(
        "azclock-span-h-min",
        &[("h", Arg::from(hours.to_string())), ("min", Arg::from(minutes.to_string()))],
    )
}

/// A city's offset from here, in minutes: "same time", "+7 h", "-6 h",
/// "+5:30 h", "-2:30 h".
#[must_use]
pub fn offset_difference(minutes: i32) -> String {
    if minutes == 0 {
        return t("azclock-same-time");
    }
    let sign = if minutes > 0 { '+' } else { '-' };
    let abs = minutes.unsigned_abs();
    let (h, m) = (abs / 60, abs % 60);
    if m == 0 {
        span_h(format!("{sign}{h}"))
    } else {
        span_h(format!("{sign}{h}:{m:02}"))
    }
}

/// A preset's or a length's label: "1 min", "25 min", "1 h", "1 h 30 min".
#[must_use]
pub fn minutes(total: u32) -> String {
    let (h, m) = (total / 60, total % 60);
    match (h, m) {
        (0, m) => span_min(m),
        (h, 0) => span_h(h),
        (h, m) => span_h_min(h, m),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stopwatch_shows_hundredths_and_always_the_hours() {
        let _words = crate::l10n::in_english();
        assert_eq!(stopwatch(0), "00:00:00.00");
        assert_eq!(stopwatch(257_369), "00:04:17.36", "hundredths are cut, not rounded");
        assert_eq!(stopwatch(3_723_450), "01:02:03.45");
    }

    #[test]
    fn a_lap_shows_hours_only_once_there_are_some() {
        let _words = crate::l10n::in_english();
        assert_eq!(lap(51_120), "00:51.12");
        assert_eq!(lap(257_360), "04:17.36");
        assert_eq!(lap(3_723_450), "1:02:03.45");
    }

    #[test]
    fn a_countdown_rounds_up_to_the_second() {
        let _words = crate::l10n::in_english();
        assert_eq!(countdown(347_001), "05:48");
        assert_eq!(countdown(348_000), "05:48");
        assert_eq!(countdown(1), "00:01");
        assert_eq!(countdown(0), "00:00");
        assert_eq!(countdown(-5), "00:00");
        assert_eq!(countdown(3_948_000), "1:05:48");
    }

    #[test]
    fn a_time_of_day_reads_in_24_or_12_hours() {
        let _words = crate::l10n::in_english();
        assert_eq!(clock(6, 30, false), "06:30");
        assert_eq!(clock(6, 30, true), "6:30 AM");
        assert_eq!(clock(0, 5, true), "12:05 AM");
        assert_eq!(clock(12, 0, true), "12:00 PM");
        assert_eq!(clock(23, 59, true), "11:59 PM");
    }

    #[test]
    fn how_long_until_reads_in_days_hours_and_minutes() {
        let _words = crate::l10n::in_english();
        assert_eq!(until(20_000), "less than a minute");
        assert_eq!(until(3 * 60_000 + 59_000), "3 min", "minutes are cut");
        assert_eq!(until((15 * 60 + 58) * 60_000), "15 h 58 min");
        assert_eq!(until(2 * 3_600_000), "2 h");
        assert_eq!(until(26 * 3_600_000), "1 day 2 h");
        assert_eq!(until(72 * 3_600_000 + 60_000), "3 days");
    }

    #[test]
    fn a_city_offset_reads_in_hours() {
        let _words = crate::l10n::in_english();
        assert_eq!(offset_difference(0), "same time");
        assert_eq!(offset_difference(420), "+7 h");
        assert_eq!(offset_difference(-360), "-6 h");
        assert_eq!(offset_difference(330), "+5:30 h");
        assert_eq!(offset_difference(-150), "-2:30 h");
    }

    #[test]
    fn a_length_reads_in_minutes_and_hours() {
        let _words = crate::l10n::in_english();
        assert_eq!(minutes(1), "1 min");
        assert_eq!(minutes(25), "25 min");
        assert_eq!(minutes(60), "1 h");
        assert_eq!(minutes(90), "1 h 30 min");
    }
}

#[cfg(test)]
#[path = "fmt_test.rs"]
mod fmt_test;
