//! No azul types here: the formats AzCtl writes, tested without a window.

use super::*;

#[test]
fn sizes_read_in_decimal_units_with_one_decimal() {
    let _words = crate::l10n::in_english();
    assert_eq!(bytes(0), "0 B");
    assert_eq!(bytes(999), "999 B");
    assert_eq!(bytes(1_000), "1.0 kB");
    assert_eq!(bytes(41_152), "41.2 kB");
    assert_eq!(bytes(68_719_476_736), "68.7 GB");
    assert_eq!(bytes(206_158_430_208), "206.2 GB");
    assert_eq!(bytes(2_000_000_000_000), "2.0 TB");
    assert_eq!(bytes(-5), "0 B", "a negative size reads as nothing");
}

#[test]
fn a_rate_is_bytes_per_second() {
    let _words = crate::l10n::in_english();
    assert_eq!(rate(46_153_846.1), "46.2 MB/s");
    assert_eq!(rate(0.0), "0 B/s");
    assert_eq!(rate(f64::NAN), "0 B/s", "no rate is no rate");
}

#[test]
fn a_duration_reads_in_its_largest_two_units() {
    let _words = crate::l10n::in_english();
    assert_eq!(duration(0), "0 s");
    assert_eq!(duration(4), "4 s");
    assert_eq!(duration(95), "1 min 35 s");
    assert_eq!(duration(3_600), "1 h");
    assert_eq!(duration(3 * 86_400 + 7_200), "3 d 2 h");
    assert_eq!(duration(-3), "0 s");
}

#[test]
fn an_age_says_how_long_ago() {
    let _words = crate::l10n::in_english();
    assert_eq!(ago(1_000, 1_004), "4 s ago");
    assert_eq!(ago(1_000, 1_000), "just now");
    assert_eq!(ago(1_000, 990), "just now", "a clock behind the answer is not the future");
    assert_eq!(ago(1_000, 1_000 + 7_260), "2 h 1 min ago");
}

#[test]
fn utc_times_come_from_unix_seconds() {
    let _words = crate::l10n::in_english();
    assert_eq!(civil_from_days(0), (1970, 1, 1));
    assert_eq!(civil_from_days(-1), (1969, 12, 31));
    assert_eq!(civil_from_days(19_723), (2024, 1, 1));
    assert_eq!(civil_from_days(19_782), (2024, 2, 29), "a leap day");
    assert_eq!(utc(0), "1970-01-01 00:00:00 UTC");
    assert_eq!(utc(1_759_900_000), "2025-10-08 05:06:40 UTC");
    assert_eq!(utc_date(1_767_225_600), "2026-01-01");
    assert_eq!(utc_time(1_759_900_000), "05:06:40");
}

#[test]
fn shares_and_milliseconds() {
    let _words = crate::l10n::in_english();
    assert_eq!(percent(0.012), "1.2 %");
    assert_eq!(percent(0.52), "52.0 %");
    assert_eq!(percent(f64::INFINITY), "-");
    assert_eq!(millis(Some(12.34)), "12.3 ms");
    assert_eq!(millis(Some(0.05)), "0.1 ms");
    assert_eq!(millis(None), "-");
}

#[test]
fn an_amount_is_euro_and_cents() {
    let _words = crate::l10n::in_english();
    assert_eq!(eur(499), "EUR 4.99");
    assert_eq!(eur(0), "EUR 0.00");
    assert_eq!(eur(1_299), "EUR 12.99");
    assert_eq!(eur(123_456), "EUR 1,234.56", "grouped as the language groups");
    assert_eq!(eur(-50), "-EUR 0.50", "a refund the other way");
}

#[test]
fn a_path_under_the_home_directory_shows_as_tilde() {
    let dir = std::env::var("HOME").unwrap_or_default();
    if dir.is_empty() {
        return;
    }
    assert_eq!(home(&format!("{dir}/bin/azctl")), "~/bin/azctl");
    assert_eq!(home("/usr/local/bin/azctl"), "/usr/local/bin/azctl");
}
