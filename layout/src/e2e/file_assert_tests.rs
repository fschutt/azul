//! `assert_file`: what a file under the data folder must hold, the paths that could leave the folder, the read cap, and the step through the
//! real dispatcher on a headless window (the folder is the window's setting, `AZ_E2E_DATA_DIR`).

use std::path::{Path, PathBuf};

use serde_json::json;

use super::{
    file_assert::assert_file,
    run_e2e_test_with_settings, AssertionResult, E2eTest,
};
use crate::settings::{E2eSettings, LayoutSettings};

const CAP: u64 = 1 << 20;

/// A fresh folder of this test, with the calendar an app exported in it.
fn data_folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("azul-assert-file-{name}-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    std::fs::create_dir_all(dir.join("exports")).expect("the folder of the test");
    std::fs::write(dir.join("exports/Tasks.ics"), CALENDAR).expect("the exported file");
    dir
}

const CALENDAR: &str = "BEGIN:VCALENDAR\nVERSION:2.0\nEND:VCALENDAR\n";

fn check(dir: &Path, params: serde_json::Value) -> AssertionResult {
    assert_file(&params, Some(dir), CAP)
}

fn failed_with(result: &AssertionResult, needle: &str) {
    assert!(!result.passed, "expected a failure naming {needle:?}, it passed: {}", result.message);
    let all = format!(
        "{} | expected {:?} | actual {:?}",
        result.message, result.expected, result.actual
    );
    assert!(all.contains(needle), "expected {needle:?} in: {all}");
}

#[test]
fn a_file_that_holds_what_the_step_says_passes_and_the_answer_has_its_size() {
    let dir = data_folder("holds");
    let size = CALENDAR.len();

    let exists = check(&dir, json!({ "path": "data:exports/Tasks.ics" }));
    assert!(exists.passed, "{}", exists.message);
    assert!(exists.message.contains(&format!("{size} bytes")), "the size is in the answer: {}", exists.message);

    let all = check(
        &dir,
        json!({ "path": "data:exports/Tasks.ics", "contains": "BEGIN:VCALENDAR", "min_bytes": size }),
    );
    assert!(all.passed, "{}", all.message);
    assert!(all.message.contains("BEGIN:VCALENDAR") && all.message.contains(&format!("{size} bytes")), "{}", all.message);

    // The same file, spelled with a `./`, a doubled slash or a backslash, is the same file.
    for path in ["data:./exports//Tasks.ics", "data:exports\\Tasks.ics"] {
        let spelled = check(&dir, json!({ "path": path }));
        assert!(spelled.passed, "{path}: {}", spelled.message);
    }
}

#[test]
fn a_text_the_file_lacks_and_a_file_that_is_too_short_fail_with_what_is_there() {
    let dir = data_folder("lacks");

    let lacks = check(&dir, json!({ "path": "data:exports/Tasks.ics", "contains": "BEGIN:VTODO" }));
    failed_with(&lacks, "BEGIN:VTODO");
    failed_with(&lacks, &format!("{} bytes", CALENDAR.len()));
    failed_with(&lacks, "BEGIN:VCALENDAR");

    let short = check(&dir, json!({ "path": "data:exports/Tasks.ics", "min_bytes": CALENDAR.len() + 1 }));
    failed_with(&short, &format!(">= {} bytes", CALENDAR.len() + 1));
    failed_with(&short, &format!("{} bytes", CALENDAR.len()));
}

#[test]
fn absent_holds_for_a_file_that_is_not_there_and_fails_for_one_that_is() {
    let dir = data_folder("absent");

    let gone = check(&dir, json!({ "path": "data:exports/Old.ics", "absent": true }));
    assert!(gone.passed, "{}", gone.message);
    let gone_folder = check(&dir, json!({ "path": "data:nothing/at/all.ics", "absent": true }));
    assert!(gone_folder.passed, "a folder that is not there holds no file: {}", gone_folder.message);

    let there = check(&dir, json!({ "path": "data:exports/Tasks.ics", "absent": true }));
    failed_with(&there, "exists");
    failed_with(&there, &format!("a file of {} bytes", CALENDAR.len()));
    let folder = check(&dir, json!({ "path": "data:exports", "absent": true }));
    failed_with(&folder, "a folder");

    // `absent: false` is no constraint at all.
    let present = check(&dir, json!({ "path": "data:exports/Tasks.ics", "absent": false }));
    assert!(present.passed, "{}", present.message);
}

#[test]
fn a_missing_file_says_what_its_folder_holds_instead() {
    let dir = data_folder("missing");
    std::fs::write(dir.join("exports/Tasks-2026.ics"), "x").expect("a second export");

    let result = check(&dir, json!({ "path": "data:exports/Task.ics" }));
    failed_with(&result, "does not exist");
    failed_with(&result, "data:exports/ holds Tasks-2026.ics, Tasks.ics");

    // A folder the app never made: the nearest folder that exists is the one listed.
    let no_folder = check(&dir, json!({ "path": "data:backups/2026/Tasks.ics" }));
    failed_with(&no_folder, "data: holds exports");

    let empty = data_folder("missing-empty");
    std::fs::remove_file(empty.join("exports/Tasks.ics")).expect("the file of the fixture");
    let none = check(&empty, json!({ "path": "data:exports/Tasks.ics" }));
    failed_with(&none, "data:exports/ is empty");
}

#[test]
fn a_folder_is_no_file_and_the_data_folder_itself_is_not_one_either() {
    let dir = data_folder("folder");
    failed_with(&check(&dir, json!({ "path": "data:exports" })), "is not a file");
    failed_with(&check(&dir, json!({ "path": "data:exports" })), "a folder");
    failed_with(&check(&dir, json!({ "path": "data:" })), "names the data folder itself");
    failed_with(&check(&dir, json!({ "path": "data:." })), "names the data folder itself");
}

#[test]
fn a_path_that_could_leave_the_data_folder_is_refused_before_the_disk_is_read() {
    let dir = data_folder("leave");
    // Next to the data folder, where a `..` would land.
    let outside = dir.with_file_name(format!("azul-assert-file-leave-outside-{}.txt", std::process::id()));
    std::fs::write(&outside, "secret").expect("the file outside");
    let outside_name = outside.file_name().expect("a name").to_string_lossy().into_owned();

    for (path, why) in [
        (format!("data:../{outside_name}"), ".."),
        ("data:exports/../../x".to_string(), ".."),
        ("data:exports\\..\\..\\x".to_string(), ".."),
        ("data:/etc/passwd".to_string(), "absolute"),
        ("data:C:\\Windows\\win.ini".to_string(), "absolute"),
        ("data:exports/a\0b".to_string(), "NUL"),
    ] {
        for absent in [false, true] {
            let result = check(&dir, json!({ "path": path, "absent": absent }));
            failed_with(&result, "is refused");
            failed_with(&result, why);
        }
    }
    drop(std::fs::remove_file(&outside));
}

#[cfg(unix)]
#[test]
fn a_link_in_the_data_folder_that_leads_outside_is_refused() {
    let dir = data_folder("link");
    let outside = data_folder("link-outside");
    std::os::unix::fs::symlink(&outside, dir.join("elsewhere")).expect("a link to a folder outside");
    std::os::unix::fs::symlink(outside.join("exports/Tasks.ics"), dir.join("Tasks-link.ics")).expect("a link to a file outside");

    for path in ["data:elsewhere/exports/Tasks.ics", "data:Tasks-link.ics"] {
        let result = check(&dir, json!({ "path": path, "contains": "BEGIN" }));
        failed_with(&result, "outside");
    }
    // A link that stays inside is a file like any other.
    std::os::unix::fs::symlink(dir.join("exports/Tasks.ics"), dir.join("inside.ics")).expect("a link inside");
    let inside = check(&dir, json!({ "path": "data:inside.ics", "contains": "BEGIN:VCALENDAR" }));
    assert!(inside.passed, "{}", inside.message);
}

#[test]
fn the_path_needs_the_data_prefix_and_a_data_folder_that_is_there() {
    let dir = data_folder("prefix");
    failed_with(&check(&dir, json!({ "path": "exports/Tasks.ics" })), "must start with `data:`");
    failed_with(&check(&dir, json!({ "path": "/etc/passwd" })), "must start with `data:`");
    failed_with(&check(&dir, json!({})), "missing 'path'");
    failed_with(&check(&dir, json!({ "path": 7 })), "'path' must be a text");

    let no_folder = assert_file(&json!({ "path": "data:exports/Tasks.ics" }), None, CAP);
    failed_with(&no_folder, "AZ_E2E_DATA_DIR");
    let gone = assert_file(&json!({ "path": "data:exports/Tasks.ics" }), Some(&dir.join("not-there")), CAP);
    failed_with(&gone, "cannot be read");
    // Even `absent` does not pass vacuously under a folder that is not there.
    let gone_absent = assert_file(&json!({ "path": "data:x", "absent": true }), Some(&dir.join("not-there")), CAP);
    failed_with(&gone_absent, "cannot be read");
}

#[test]
fn a_constraint_that_would_hold_for_every_file_is_refused() {
    let dir = data_folder("constraints");
    failed_with(&check(&dir, json!({ "path": "data:exports/Tasks.ics", "contains": "" })), "'contains' is empty");
    failed_with(&check(&dir, json!({ "path": "data:exports/Tasks.ics", "contains": 3 })), "'contains' must be a text");
    failed_with(&check(&dir, json!({ "path": "data:exports/Tasks.ics", "min_bytes": -1 })), "'min_bytes' must be a whole number");
    failed_with(&check(&dir, json!({ "path": "data:exports/Tasks.ics", "min_bytes": "10" })), "'min_bytes' must be a whole number");
    failed_with(&check(&dir, json!({ "path": "data:exports/Tasks.ics", "absent": "yes" })), "'absent' must be true or false");
    failed_with(
        &check(&dir, json!({ "path": "data:exports/Tasks.ics", "absent": true, "contains": "BEGIN" })),
        "cannot say what is in it",
    );
    failed_with(
        &check(&dir, json!({ "path": "data:exports/Tasks.ics", "absent": true, "min_bytes": 1 })),
        "cannot say what is in it",
    );
}

#[test]
fn the_read_cap_limits_the_search_and_the_answer_says_so() {
    let dir = data_folder("cap");
    let mut long = "x".repeat(100);
    long.push_str("THE END");
    std::fs::write(dir.join("long.txt"), &long).expect("a long file");
    let size = long.len();

    let capped = assert_file(&json!({ "path": "data:long.txt", "contains": "THE END" }), Some(&dir), 10);
    failed_with(&capped, "in the part read");
    failed_with(&capped, "AZ_E2E_FILE_READ_CAP");
    failed_with(&capped, &format!("{size} bytes, the first 10 read"));

    let in_the_part = assert_file(&json!({ "path": "data:long.txt", "contains": "xxx" }), Some(&dir), 10);
    assert!(in_the_part.passed, "what is in the part read is found: {}", in_the_part.message);

    let all = assert_file(&json!({ "path": "data:long.txt", "contains": "THE END" }), Some(&dir), u64::MAX);
    assert!(all.passed, "no limit reads the whole file: {}", all.message);

    // The size alone never reads the file: a cap of nothing does not matter to it.
    let sized = assert_file(&json!({ "path": "data:long.txt", "min_bytes": size }), Some(&dir), 0);
    assert!(sized.passed, "{}", sized.message);
}

#[test]
fn bytes_that_are_no_utf8_are_searched_as_text_all_the_same() {
    let dir = data_folder("binary");
    std::fs::write(dir.join("card.vcf"), b"BEGIN:VCARD\n\xff\xfeFN:Ada\nEND:VCARD\n").expect("a card with stray bytes");
    let result = check(&dir, json!({ "path": "data:card.vcf", "contains": "FN:Ada" }));
    assert!(result.passed, "{}", result.message);
}

/// The step through the real dispatcher: the folder and the cap are the window's settings.
fn run(settings: &LayoutSettings, steps: serde_json::Value) -> Vec<(usize, String, Option<String>)> {
    let mut scenario = json!({
        "name": "assert_file",
        "config": { "continue_on_failure": true },
        "setup": { "window_width": 200, "window_height": 100, "dpi": 96 },
    });
    scenario["steps"] = steps;
    let test: E2eTest = serde_json::from_value(scenario).expect("the scenario literal is a valid E2eTest");
    run_e2e_test_with_settings(&test, settings)
        .steps
        .into_iter()
        .map(|step| (step.step_index, step.status, step.error))
        .collect()
}

fn settings_with(data_dir: Option<PathBuf>, file_read_cap: Option<u64>) -> LayoutSettings {
    LayoutSettings {
        e2e: E2eSettings { data_dir, file_read_cap, ..E2eSettings::default() },
        ..LayoutSettings::default()
    }
    .for_own_scenarios()
}

#[test]
fn the_step_reads_the_folder_and_the_cap_from_the_settings_of_its_window() {
    let dir = data_folder("dispatcher");
    let mut long = "x".repeat(100);
    long.push_str("THE END");
    std::fs::write(dir.join("long.txt"), &long).expect("a long file");

    let steps = json!([
        { "op": "assert_file", "path": "data:exports/Tasks.ics", "contains": "BEGIN:VCALENDAR", "min_bytes": 10 },
        { "op": "assert_file", "path": "data:exports/Old.ics", "absent": true },
        { "op": "assert_file", "path": "data:exports/Old.ics" },
        { "op": "assert_file", "path": "data:../x" },
        { "op": "assert_file", "path": "data:exports/Tasks.ics", "min_byte": 10 },
        { "op": "assert_file", "path": "data:long.txt", "contains": "THE END" },
    ]);
    let report = |rows: &[(usize, String, Option<String>)]| format!("{rows:#?}");

    // No cap setting: the default cap reads the whole (small) file.
    let rows = run(&settings_with(Some(dir.clone()), None), steps.clone());
    let red: Vec<usize> = rows.iter().filter(|row| row.1 != "pass").map(|row| row.0).collect();
    assert_eq!(red, vec![2, 3, 4], "only the missing file, the path out of the folder and the typo fail:\n{}", report(&rows));
    let error = |index: usize| rows[index].2.clone().unwrap_or_default();
    assert!(error(2).contains("does not exist"), "{}", report(&rows));
    assert!(error(3).contains("is refused"), "{}", report(&rows));
    assert!(error(4).contains("unknown parameter 'min_byte'"), "a typo'd bound asserts nothing and says so: {}", report(&rows));

    // A cap of fifteen bytes (the first step's text is 15 long): the text at the end of the long file is out of reach, and the answer says why.
    let capped = run(&settings_with(Some(dir.clone()), Some(15)), steps.clone());
    let red: Vec<usize> = capped.iter().filter(|row| row.1 != "pass").map(|row| row.0).collect();
    assert_eq!(red, vec![2, 3, 4, 5], "{}", report(&capped));
    assert!(capped[5].2.clone().unwrap_or_default().contains("in the part read"), "{}", report(&capped));

    // The explicit 0 reads without a limit.
    let unlimited = run(&settings_with(Some(dir), Some(0)), steps);
    let red: Vec<usize> = unlimited.iter().filter(|row| row.1 != "pass").map(|row| row.0).collect();
    assert_eq!(red, vec![2, 3, 4], "{}", report(&unlimited));

    // No folder in the settings: every step says so.
    let none = run(&settings_with(None, None), json!([{ "op": "assert_file", "path": "data:exports/Tasks.ics" }]));
    assert_eq!(none[0].1, "fail");
    assert!(none[0].2.clone().unwrap_or_default().contains("AZ_E2E_DATA_DIR"), "{none:?}");
}
