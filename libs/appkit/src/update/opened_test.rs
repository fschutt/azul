//! What an app writes about its start, and which line comes of it.

use azul_storage::testing::TempDir;

use super::*;

/// A computer where 1.1.0 was just put in place of 1.0.0.
fn updated(what: &str) -> (TempDir, AppPaths) {
    let dir = TempDir::new(what);
    let home = dir.path().join(".azlin");
    let paths = AppPaths::new(&home, &home.join("apps"), "azwriter");
    for (folder, version) in [(paths.current(), "1.1.0"), (paths.prev(), "1.0.0")] {
        let release = Release {
            version: version.into(),
            ..Release::default()
        };
        write_json(&folder.join(RELEASE_FILE), &release).unwrap();
    }
    (dir, paths)
}

fn line(paths: &AppPaths, now: u64, runs: bool) -> Option<String> {
    did_not_open(paths, now, |_| runs).map(|line| format!("{} -> {}", line.version, line.back))
}

#[test]
fn a_version_without_a_window_is_named_until_it_opens() {
    let (_dir, paths) = updated("opened-line");
    assert_eq!(
        line(&paths, 1_000, false),
        None,
        "nobody has started it, or it does not report"
    );
    assert_eq!(started(&paths, "1.1.0", 1_000), Report::Due);
    assert_eq!(line(&paths, 1_060, true), None, "its window may still come");
    assert_eq!(
        line(&paths, 1_061, true).as_deref(),
        Some("1.1.0 -> 1.0.0"),
        "it hangs"
    );
    assert_eq!(
        line(&paths, 1_001, false).as_deref(),
        Some("1.1.0 -> 1.0.0"),
        "it has ended"
    );
    assert_eq!(line(&paths, 900, true), None, "a clock that was set back");

    // It opens at the next try, and is not asked again after that.
    assert_eq!(started(&paths, "1.1.0", 2_000), Report::Due);
    drawn(&paths, "1.1.0");
    assert_eq!(line(&paths, 9_000, false), None);
    assert_eq!(started(&paths, "1.1.0", 3_000), Report::Done);
    assert_eq!(line(&paths, 9_000, false), None);
}

#[test]
fn a_record_that_says_nothing_shows_no_line() {
    let (_dir, paths) = updated("opened-nothing");
    // of another version than the one in place
    assert_eq!(started(&paths, "1.0.9", 1_000), Report::Due);
    assert_eq!(line(&paths, 9_000, false), None);
    // damaged
    std::fs::write(file(&paths), "{").unwrap();
    assert_eq!(line(&paths, 9_000, false), None);
    // It could not be written: a folder is in its place.
    std::fs::remove_file(file(&paths)).unwrap();
    std::fs::create_dir_all(file(&paths).join("x")).unwrap();
    assert_eq!(started(&paths, "1.1.0", 1_000), Report::Done);
    assert_eq!(line(&paths, 9_000, false), None);
    std::fs::remove_dir_all(file(&paths)).unwrap();
    // There is no version to go back to.
    std::fs::remove_dir_all(paths.prev()).unwrap();
    assert_eq!(started(&paths, "1.1.0", 1_000), Report::Done);
    assert!(!file(&paths).exists());
}
