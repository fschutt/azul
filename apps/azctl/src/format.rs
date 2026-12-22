//! How AzCtl writes numbers, sizes, times and durations: no clock crate (UTC from unix seconds
//! by the civil-from-days algorithm). A decimal mark and money follow the window's language
//! (`l10n`); a date stays ISO, which every language reads.

use crate::l10n::{self, t, t_args, Arg};

/// The decimal units of [`bytes`].
const UNITS: [&str; 6] = ["B", "kB", "MB", "GB", "TB", "PB"];

/// A size in bytes in decimal units with one decimal: `41.2 kB`, `68.7 GB`; a negative size
/// reads as nothing.
#[must_use]
pub fn bytes(n: i64) -> String {
    if n < 1_000 {
        return format!("{} B", n.max(0));
    }
    #[allow(clippy::cast_precision_loss)] // sizes far below 2^52 bytes are exact enough
    let value = n as f64;
    scaled(value)
}

/// `value` (at least 1000) in the largest unit it fills, one decimal.
fn scaled(value: f64) -> String {
    let mut v = value;
    let mut unit = 0;
    while v >= 1_000.0 && unit + 1 < UNITS.len() {
        v /= 1_000.0;
        unit += 1;
    }
    l10n::decimal(&format!("{v:.1} {}", UNITS[unit]))
}

/// A rate in bytes per second: `46.2 MB/s`.
#[must_use]
pub fn rate(bytes_per_sec: f64) -> String {
    if !bytes_per_sec.is_finite() || bytes_per_sec < 1.0 {
        return "0 B/s".to_string();
    }
    if bytes_per_sec < 1_000.0 {
        return format!("{bytes_per_sec:.0} B/s");
    }
    format!("{}/s", scaled(bytes_per_sec))
}

/// A duration in its largest two units: `4 s`, `1 min 35 s`, `1 h`, `3 d 2 h`.
#[must_use]
pub fn duration(secs: i64) -> String {
    let s = secs.max(0);
    let units: [(i64, &str); 4] = [(86_400, "d"), (3_600, "h"), (60, "min"), (1, "s")];
    for (i, (size, name)) in units.iter().enumerate() {
        if s >= *size || *size == 1 {
            let first = s / size;
            let rest = s % size;
            let mut out = format!("{first} {name}");
            if let Some((next, next_name)) = units.get(i + 1) {
                let second = rest / next;
                if second > 0 {
                    out.push_str(&format!(" {second} {next_name}"));
                }
            }
            return out;
        }
    }
    "0 s".to_string()
}

/// How long ago `then` was at `now` (unix seconds): `4 s ago`, `just now`.
#[must_use]
pub fn ago(then: i64, now: i64) -> String {
    let secs = now - then;
    if secs <= 0 {
        return t("azctl-word-just-now");
    }
    t_args("azctl-word-ago", &[("duration", Arg::from(duration(secs)))])
}

/// `(year, month, day)` of day `days` since 1970-01-01 (Howard Hinnant's civil_from_days).
#[must_use]
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097); // [0, 146096]
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = if m <= 2 { y + 1 } else { y };
    (
        year,
        u32::try_from(m).unwrap_or(1),
        u32::try_from(d).unwrap_or(1),
    )
}

/// `2026-10-08 14:02:11 UTC`.
#[must_use]
pub fn utc(unix: i64) -> String {
    format!("{} {} UTC", utc_date(unix), utc_time(unix))
}

/// `2026-10-08`.
#[must_use]
pub fn utc_date(unix: i64) -> String {
    let (y, m, d) = civil_from_days(unix.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// `14:02:11`.
#[must_use]
pub fn utc_time(unix: i64) -> String {
    let s = unix.rem_euclid(86_400);
    format!("{:02}:{:02}:{:02}", s / 3_600, (s % 3_600) / 60, s % 60)
}

/// A share as a percentage with one decimal: `1.2 %`.
#[must_use]
pub fn percent(fraction: f64) -> String {
    if !fraction.is_finite() {
        return "-".to_string();
    }
    l10n::decimal(&format!("{:.1} %", fraction * 100.0))
}

/// An amount in euro cents as the language writes it: `EUR 4.99`, `-EUR 0.50`; `4,99 EUR` in
/// German.
#[must_use]
pub fn eur(cents: i64) -> String {
    l10n::money(cents, "EUR")
}

/// An amount in its own currency; the euro where none is named (ARCH27 K8-13: every payment
/// amount was shown as euros).
#[must_use]
pub fn money(cents: i64, currency: Option<&str>) -> String {
    l10n::money(cents, currency.filter(|c| !c.is_empty()).unwrap_or("EUR"))
}

/// A probe's time: `12.3 ms`, `-` when there is none.
#[must_use]
pub fn millis(ms: Option<f64>) -> String {
    match ms {
        Some(v) if v.is_finite() => l10n::decimal(&format!("{v:.1} ms")),
        _ => "-".to_string(),
    }
}

/// A path for the eye: the home directory as `~`, so a window or a picture of it names no user.
#[must_use]
pub fn home(path: &str) -> String {
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && path.starts_with(&home) => format!("~{}", &path[home.len()..]),
        _ => path.to_string(),
    }
}

/// Now, in unix seconds (the system clock).
#[must_use]
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

#[cfg(test)]
#[path = "tests/format_tests.rs"]
mod tests;
