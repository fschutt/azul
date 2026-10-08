//! How AzCtl writes numbers, sizes, times and durations: plain Rust, no azul types, no clock
//! crate (UTC from unix seconds by the civil-from-days algorithm).

/// A size in bytes in decimal units with one decimal: `41.2 kB`, `68.7 GB`; a negative size
/// reads as nothing.
#[must_use]
pub fn bytes(n: i64) -> String {
    let _ = n;
    todo!()
}

/// A rate in bytes per second: `46.2 MB/s`.
#[must_use]
pub fn rate(bytes_per_sec: f64) -> String {
    let _ = bytes_per_sec;
    todo!()
}

/// A duration in its largest two units: `4 s`, `1 min 35 s`, `1 h`, `3 d 2 h`.
#[must_use]
pub fn duration(secs: i64) -> String {
    let _ = secs;
    todo!()
}

/// How long ago `then` was at `now` (unix seconds): `4 s ago`, `just now`.
#[must_use]
pub fn ago(then: i64, now: i64) -> String {
    let _ = (then, now);
    todo!()
}

/// `(year, month, day)` of day `days` since 1970-01-01 (Howard Hinnant's civil_from_days).
#[must_use]
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let _ = days;
    todo!()
}

/// `2026-10-08 14:02:11 UTC`.
#[must_use]
pub fn utc(unix: i64) -> String {
    let _ = unix;
    todo!()
}

/// `2026-10-08`.
#[must_use]
pub fn utc_date(unix: i64) -> String {
    let _ = unix;
    todo!()
}

/// `14:02:11`.
#[must_use]
pub fn utc_time(unix: i64) -> String {
    let _ = unix;
    todo!()
}

/// A share as a percentage with one decimal: `1.2 %`.
#[must_use]
pub fn percent(fraction: f64) -> String {
    let _ = fraction;
    todo!()
}

/// A probe's time: `12.3 ms`, `-` when there is none.
#[must_use]
pub fn millis(ms: Option<f64>) -> String {
    let _ = ms;
    todo!()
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
