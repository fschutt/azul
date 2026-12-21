//! Numbers as the window's language writes them, and the export's times.

use azul_appkit::l10n::set_locale;

use super::*;

/// "962,560 K" is not even a kilobyte to a German reader.
#[test]
fn a_german_window_groups_with_points_and_writes_a_decimal_comma() {
    let _words = crate::l10n::in_english();
    assert_eq!(format_k(940 << 20), "962,560 K");
    assert_eq!(crate::table::format_rate(1536.0), "1.5 KB/s");
    let _language = set_locale("de-DE");
    assert_eq!(format_k(940 << 20), "962.560 K");
    assert_eq!(grouped(999), "999");
    assert_eq!(crate::table::format_rate(1536.0), "1,5 KB/s");
    let _language = set_locale("en-US");
}

/// The update speed changed, and the monitor was paused: each reading keeps the time it was taken at.
#[test]
fn the_export_counts_the_time_that_passed_not_the_update_speed_of_now() {
    let mut m = Model::new();
    for elapsed_ms in [0, 500, 60_000, 2_000] {
        m.apply(Snapshot { elapsed_ms, ..Snapshot::default() });
    }
    let csv = m.history_csv();
    let ages: Vec<&str> = csv.lines().skip(1).map(|l| l.split(',').next().unwrap_or("")).collect();
    assert_eq!(ages, ["62.5", "62", "2", "0"]);
}
