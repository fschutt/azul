//! What a `codegen` run writes: a file only when its content changed (its modification time stays otherwise), the line and the list of
//! every file, the split of a multi-file output, the removal of what an earlier run left, and the check that a folder holds the
//! finished output of a key.

use std::collections::BTreeSet;
use std::fs;
use std::time::{Duration, SystemTime};

use super::*;

/// The SHA-256 of the three bytes `abc`.
const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

fn long_ago() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000)
}

fn set_mtime(path: &std::path::Path, time: SystemTime) {
    fs::OpenOptions::new().write(true).open(path).expect("the file opens").set_modified(time).expect("the time is set");
}

#[test]
fn a_file_is_written_when_it_is_new_or_differs_and_its_modification_time_stays_when_it_is_the_same() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let path = dir.path().join("sub/azul.h");

    assert!(write_if_changed(&path, b"abc").expect("a new file"), "a file that is not there is written");
    set_mtime(&path, long_ago());

    assert!(!write_if_changed(&path, b"abc").expect("the same content"), "the same bytes are not written again");
    assert_eq!(fs::metadata(&path).expect("metadata").modified().expect("mtime"), long_ago());

    assert!(write_if_changed(&path, b"abd").expect("another content of the same size"));
    assert_eq!(fs::read(&path).expect("content"), b"abd");
    assert!(fs::metadata(&path).expect("metadata").modified().expect("mtime") > long_ago());

    assert!(write_if_changed(&path, b"abcd").expect("another size"));
    assert_eq!(fs::read(&path).expect("content"), b"abcd");
}

#[test]
fn the_writer_logs_the_line_of_every_file_and_keeps_its_path_size_and_hash() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let mut writer = StepWriter::new(dir.path());
    writer.write_text("one/azul.h", "abc").expect("written");
    writer.note("[note] a line without a file");

    let totals = writer.finish();
    assert_eq!(
        totals.files,
        [OutputFile { path: String::from("one/azul.h"), bytes: 3, sha256: ABC.to_string() }]
    );
    assert_eq!(totals.changed, 1);
    assert_eq!(
        totals.lines,
        [format!("[OK] Generated {} (3 bytes)", dir.path().join("one").join("azul.h").display()), String::from("[note] a line without a file")]
    );
}

#[test]
fn a_file_written_again_with_the_same_content_is_not_counted_as_changed() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let mut first = StepWriter::new(dir.path());
    first.write_text("a.txt", "abc").expect("written");
    assert_eq!(first.finish().changed, 1);

    let mut second = StepWriter::new(dir.path());
    second.write_text("a.txt", "abc").expect("written");
    let totals = second.finish();
    assert_eq!(totals.changed, 0);
    assert_eq!(totals.files.len(), 1, "the file is in the list whether or not it was written");
}

#[test]
fn a_path_written_twice_by_one_step_is_listed_once_with_the_last_content() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let mut writer = StepWriter::new(dir.path());
    writer.write_text("a.txt", "first").expect("written");
    writer.write_text("a.txt", "abc").expect("written");
    let totals = writer.finish();
    assert_eq!(totals.files, [OutputFile { path: String::from("a.txt"), bytes: 3, sha256: ABC.to_string() }]);
    assert_eq!(fs::read_to_string(dir.path().join("a.txt")).expect("content"), "abc");
}

#[test]
fn a_path_that_leaves_the_folder_or_names_no_file_is_refused() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let mut writer = StepWriter::new(dir.path());
    for bad in ["../outside.txt", "a/../../outside.txt", "/etc/passwd", "", "."] {
        assert!(writer.write_text(bad, "x").is_err(), "`{bad}` is refused");
    }
    assert!(!dir.path().parent().expect("a parent").join("outside.txt").exists());
}

#[test]
fn a_multi_file_output_is_split_at_its_markers_under_the_base() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let combined = "ignored before the first marker\n// ==FILE: src/a.go ==\npackage a\n\n// ==FILE: b.go ==\npackage b\n";
    let mut writer = StepWriter::new(dir.path());
    writer.write_multifile(combined, "// ==FILE:", "==", "go").expect("split");
    let totals = writer.finish();

    let paths: Vec<&str> = totals.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["go/src/a.go", "go/b.go"]);
    assert_eq!(fs::read_to_string(dir.path().join("go/src/a.go")).expect("a"), "package a\n\n");
    assert_eq!(fs::read_to_string(dir.path().join("go/b.go")).expect("b"), "package b\n");

    let mut none = StepWriter::new(dir.path());
    assert!(none.write_multifile("no marker here\n", "// ==FILE:", "==", "go").is_err());
}

#[test]
fn the_files_an_earlier_run_left_go_with_their_empty_folders_and_the_files_of_the_run_and_the_control_files_stay() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    for (rel, text) in [
        ("keep.txt", "k"),
        ("java/Kept.java", "k"),
        ("java/old/Gone.java", "g"),
        ("renamed.rb", "g"),
        (KEY_FILE, "key"),
        (INPUTS_FILE, "{}"),
        (OUTPUTS_FILE, "{}"),
    ] {
        let path = dir.path().join(rel);
        fs::create_dir_all(path.parent().expect("a parent")).expect("folder");
        fs::write(path, text).expect("file");
    }
    let written: BTreeSet<String> = ["keep.txt", "java/Kept.java"].iter().map(|s| (*s).to_string()).collect();

    let removed = remove_stale(dir.path(), &written).expect("swept");
    assert_eq!(removed, 2);
    assert!(dir.path().join("keep.txt").is_file());
    assert!(dir.path().join("java/Kept.java").is_file());
    assert!(!dir.path().join("java/old").exists(), "the folder that was left empty goes");
    assert!(!dir.path().join("renamed.rb").exists());
    for control in [KEY_FILE, INPUTS_FILE, OUTPUTS_FILE] {
        assert!(dir.path().join(control).is_file(), "{control} stays");
    }
}

#[test]
fn a_folder_is_up_to_date_when_the_key_the_list_and_the_sizes_agree_and_not_otherwise() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    fs::write(dir.path().join("a.txt"), "abc").expect("file");
    fs::write(dir.path().join(INPUTS_FILE), "{}").expect("inputs");
    let files = vec![OutputFile { path: String::from("a.txt"), bytes: 3, sha256: ABC.to_string() }];
    let key = "k".repeat(64);
    fs::write(dir.path().join(OUTPUTS_FILE), outputs_json(&key, &files).expect("the list")).expect("outputs");
    fs::write(dir.path().join(KEY_FILE), format!("{key}\n")).expect("key");

    assert_eq!(is_up_to_date(dir.path(), &key), Some(files.clone()));
    assert_eq!(read_outputs(dir.path()), Some((key.clone(), files)));

    assert_eq!(is_up_to_date(dir.path(), &"x".repeat(64)), None, "another key");

    fs::write(dir.path().join("a.txt"), "abcd").expect("the file changes size");
    assert_eq!(is_up_to_date(dir.path(), &key), None, "a file of another size");
    fs::write(dir.path().join("a.txt"), "abc").expect("restored");
    assert!(is_up_to_date(dir.path(), &key).is_some());

    fs::remove_file(dir.path().join("a.txt")).expect("removed");
    assert_eq!(is_up_to_date(dir.path(), &key), None, "a file that is gone");
    fs::write(dir.path().join("a.txt"), "abc").expect("restored");

    fs::remove_file(dir.path().join(KEY_FILE)).expect("removed");
    assert_eq!(is_up_to_date(dir.path(), &key), None, "a run that stopped before it wrote its key");
}

#[test]
fn outputs_json_lists_the_key_and_every_file_and_ends_in_a_newline() {
    let files = vec![OutputFile { path: String::from("a.txt"), bytes: 3, sha256: ABC.to_string() }];
    let text = outputs_json("abc123", &files).expect("the list");
    let document: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    assert_eq!(document["key"], "abc123");
    assert_eq!(document["files"][0]["path"], "a.txt");
    assert_eq!(document["files"][0]["bytes"], 3);
    assert_eq!(document["files"][0]["sha256"], ABC);
    assert!(text.ends_with("}\n"));
}
