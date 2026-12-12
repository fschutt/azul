//! The invented table of the pictures of the website: some apps with versions and sizes, some of
//! them with a newer version, each an app of the catalog. No window.

use crate::model::{self, Status, APPS};

const NOW: u64 = 1_800_000_000;

#[test]
fn the_sample_table_has_several_catalog_apps_and_some_have_a_newer_version() {
    let rows = model::sample_installed(NOW);
    assert!(rows.len() >= 6, "several apps");
    for row in &rows {
        assert!(APPS.iter().any(|e| e.key == row.entry.key), "{} is in the catalog", row.entry.key);
        assert_eq!(row.registration.key, row.entry.key);
        assert!(row.is_managed() && row.registration.managed, "the manager may update it");
        assert!(!row.registration.version.is_empty() && row.registration.size_bytes > 0);
    }
    let newer = rows.iter().filter(|r| matches!(r.status, Status::Available(_))).count();
    assert!(newer >= 2 && newer < rows.len(), "some rows have an update, not all: {newer}");
    for row in rows.iter().filter(|r| matches!(r.status, Status::Available(_))) {
        assert_ne!(row.available(), row.registration.version, "{}", row.entry.key);
    }
}

#[test]
fn the_sample_table_names_each_app_once_and_dates_it_before_the_day_of_the_picture() {
    let rows = model::sample_installed(NOW);
    let mut keys: Vec<&str> = rows.iter().map(|r| r.entry.key).collect();
    keys.sort_unstable();
    let before = keys.len();
    keys.dedup();
    assert_eq!(keys.len(), before);
    assert!(rows.iter().all(|r| r.registration.updated_unix <= NOW));
}
