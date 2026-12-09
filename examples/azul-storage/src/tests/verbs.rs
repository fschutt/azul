//! The verbs of a drive on a folder on disk: put, get, list, remove and head, their errors and
//! their caps. No network.

use std::{
    fs,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex,
    },
};

use crate::{
    testing::TempDir,
    verbs::{
        self, Control, GetOptions, OpsError, OpsErrorKind, PutOptions, KEY_BYTES_MAX,
    },
    ByteRange, Drive, DriveError, LocalDrive, ServiceError,
};

fn drive() -> (TempDir, LocalDrive) {
    let root = TempDir::new("verbs-drive");
    let drive = LocalDrive::new(root.path().to_path_buf());
    (root, drive)
}

fn local_file(dir: &TempDir, name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let path = dir.path().join(name);
    fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn put_then_get_gives_the_file_back_and_reports_progress() {
    let (_root, drive) = drive();
    let here = TempDir::new("verbs-here");
    let source = local_file(&here, "a.bin", &vec![7u8; 100_000]);
    let seen = Mutex::new(Vec::new());
    let control = Control::none().on_progress(|done, total| seen.lock().unwrap().push((done, total)));
    let report = verbs::put_file(&drive, &source, "docs/a.bin", &PutOptions::default(), &control).unwrap();
    assert_eq!(report.path, "docs/a.bin");
    assert_eq!(report.bytes, 100_000);
    let seen = seen.lock().unwrap().clone();
    assert!(!seen.is_empty(), "the progress callback is called");
    assert!(seen.iter().all(|(_, total)| *total == Some(100_000)), "the total is the file's size");
    assert_eq!(seen.last().unwrap().0, 100_000);

    let target = here.path().join("copy.bin");
    let got = verbs::get_file(&drive, "docs/a.bin", &target, &GetOptions::default(), &Control::none()).unwrap();
    assert_eq!(got.bytes, 100_000);
    assert_eq!(fs::read(&target).unwrap(), vec![7u8; 100_000]);
    assert_eq!(fs::read_dir(here.path()).unwrap().count(), 2, "no part file is left");
}

#[test]
fn put_refuses_a_folder_a_missing_file_and_a_long_key() {
    let (_root, drive) = drive();
    let here = TempDir::new("verbs-put-refuse");
    let none = PutOptions::default();
    let control = Control::none();
    let folder = verbs::put_file(&drive, here.path(), "x", &none, &control).unwrap_err();
    assert_eq!(folder.kind, OpsErrorKind::Usage);
    let missing = verbs::put_file(&drive, &here.path().join("nope"), "x", &none, &control).unwrap_err();
    assert_eq!(missing.kind, OpsErrorKind::NotFound);
    let source = local_file(&here, "f", b"1");
    let dir_key = verbs::put_file(&drive, &source, "docs/", &none, &control).unwrap_err();
    assert_eq!(dir_key.kind, OpsErrorKind::Usage);
    let long = "k".repeat(KEY_BYTES_MAX + 1);
    let capped = verbs::put_file(&drive, &source, &long, &none, &control).unwrap_err();
    assert_eq!(capped.kind, OpsErrorKind::Limit);
    assert!(capped.message.contains("1024"), "the error names the cap: {capped}");
    let dots = verbs::put_file(&drive, &source, "a/../b", &none, &control).unwrap_err();
    assert_eq!(dots.kind, OpsErrorKind::Usage);
}

#[test]
fn create_only_does_not_replace_and_a_second_option_is_refused() {
    let (_root, drive) = drive();
    let here = TempDir::new("verbs-create");
    let source = local_file(&here, "f", b"first");
    let create = PutOptions { create_only: true, ..PutOptions::default() };
    verbs::put_file(&drive, &source, "k", &create, &Control::none()).unwrap();
    let again = verbs::put_file(&drive, &source, "k", &create, &Control::none()).unwrap_err();
    assert_eq!(again.kind, OpsErrorKind::Conflict, "{again}");
    let both = PutOptions { create_only: true, if_match: Some("x".into()) };
    let refused = verbs::put_file(&drive, &source, "k2", &both, &Control::none()).unwrap_err();
    assert_eq!(refused.kind, OpsErrorKind::Usage);
    let bytes = verbs::put_bytes(&drive, "k3", b"abc", &create).unwrap();
    assert_eq!(bytes.bytes, 3);
    assert_eq!(verbs::put_bytes(&drive, "k3", b"abc", &create).unwrap_err().kind, OpsErrorKind::Conflict);
}

#[test]
fn get_does_not_replace_a_local_file_unless_told_and_reads_a_range() {
    let (_root, drive) = drive();
    let here = TempDir::new("verbs-get");
    verbs::put_bytes(&drive, "n.txt", b"0123456789", &PutOptions::default()).unwrap();
    let target = local_file(&here, "n.txt", b"old");
    let refused = verbs::get_file(&drive, "n.txt", &target, &GetOptions::default(), &Control::none()).unwrap_err();
    assert_eq!(refused.kind, OpsErrorKind::Conflict);
    assert_eq!(fs::read(&target).unwrap(), b"old", "the local file is as it was");
    let options = GetOptions { overwrite: true, range: Some(ByteRange::new(3, Some(6))) };
    let report = verbs::get_file(&drive, "n.txt", &target, &options, &Control::none()).unwrap();
    assert_eq!(report.bytes, 4);
    assert_eq!(fs::read(&target).unwrap(), b"3456");
    // A folder as the destination: the file is named as the key is.
    let into = verbs::get_file(&drive, "n.txt", here.path(), &GetOptions { overwrite: true, range: None }, &Control::none()).unwrap();
    assert!(into.local.ends_with("n.txt"));
    assert_eq!(fs::read(here.path().join("n.txt")).unwrap(), b"0123456789");
}

#[test]
fn get_bytes_reads_a_range_and_refuses_one_outside_the_object() {
    let (_root, drive) = drive();
    verbs::put_bytes(&drive, "n", b"0123456789", &PutOptions::default()).unwrap();
    assert_eq!(verbs::get_bytes(&drive, "n", None).unwrap(), b"0123456789");
    assert_eq!(verbs::get_bytes(&drive, "n", Some(ByteRange::new(8, None))).unwrap(), b"89");
    assert_eq!(verbs::get_bytes(&drive, "n", Some(ByteRange::new(8, Some(99)))).unwrap(), b"89", "an end past the object is cut to it");
    let outside = verbs::get_bytes(&drive, "n", Some(ByteRange::new(10, None))).unwrap_err();
    assert_eq!(outside.kind, OpsErrorKind::Usage);
    assert_eq!(verbs::get_bytes(&drive, "missing", None).unwrap_err().kind, OpsErrorKind::NotFound);
    assert_eq!(verbs::get_bytes(&drive, "dir/", None).unwrap_err().kind, OpsErrorKind::Usage);
}

#[test]
fn a_stopped_get_leaves_no_file_and_a_stopped_put_writes_nothing() {
    let (_root, drive) = drive();
    let here = TempDir::new("verbs-stop");
    let source = local_file(&here, "f", &vec![1u8; 50_000]);
    verbs::put_bytes(&drive, "n", &vec![2u8; 50_000], &PutOptions::default()).unwrap();
    let stop = AtomicBool::new(true);
    let control = Control::none().with_cancel(&stop);
    let put = verbs::put_file(&drive, &source, "k", &PutOptions::default(), &control).unwrap_err();
    assert_eq!(put.kind, OpsErrorKind::Cancelled);
    assert_eq!(verbs::head(&drive, "k").unwrap_err().kind, OpsErrorKind::NotFound);
    let target = here.path().join("out");
    let get = verbs::get_file(&drive, "n", &target, &GetOptions::default(), &control).unwrap_err();
    assert_eq!(get.kind, OpsErrorKind::Cancelled);
    assert!(!target.exists());
    assert_eq!(fs::read_dir(here.path()).unwrap().count(), 1, "only the source is there");
}

#[test]
fn list_shows_one_level_or_everything_and_says_when_it_cut() {
    let (_root, drive) = drive();
    for key in ["a/1", "a/2", "a/sub/3", "b"] {
        verbs::put_bytes(&drive, key, b"x", &PutOptions::default()).unwrap();
    }
    let top = verbs::list(&drive, "", false, 100).unwrap();
    let names: Vec<&str> = top.entries.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(names, ["a/", "b"]);
    assert!(top.entries[0].is_folder && !top.entries[1].is_folder);
    assert!(!top.truncated);
    let all = verbs::list(&drive, "a/", true, 100).unwrap();
    assert_eq!(all.entries.len(), 3);
    let cut = verbs::list(&drive, "a/", true, 2).unwrap();
    assert_eq!(cut.entries.len(), 2);
    assert!(cut.truncated, "a listing says it was cut");
    assert_eq!(verbs::list(&drive, "../x", false, 10).unwrap_err().kind, OpsErrorKind::Usage);
}

#[test]
fn remove_takes_an_object_a_folder_and_says_no_to_a_mistake() {
    let (_root, drive) = drive();
    for key in ["f/1", "f/2", "f/sub/3", "keep"] {
        verbs::put_bytes(&drive, key, b"x", &PutOptions::default()).unwrap();
    }
    let control = Control::none();
    assert_eq!(verbs::remove(&drive, "nope", false, &control).unwrap_err().kind, OpsErrorKind::NotFound);
    assert_eq!(verbs::remove(&drive, "f/", false, &control).unwrap_err().kind, OpsErrorKind::Usage);
    assert_eq!(verbs::remove(&drive, "", true, &control).unwrap_err().kind, OpsErrorKind::Usage);
    assert_eq!(verbs::remove(&drive, "keep", false, &control).unwrap().removed, 1);
    let total = AtomicU64::new(0);
    let counting = Control::none().on_progress(|done, _| total.store(done, Ordering::Relaxed));
    let report = verbs::remove(&drive, "f/", true, &counting).unwrap();
    assert_eq!(report.removed, 3);
    assert!(report.failed.is_empty());
    assert_eq!(total.load(Ordering::Relaxed), 3);
    assert!(verbs::list(&drive, "", true, 100).unwrap().entries.is_empty());
}

#[test]
fn head_names_an_object_and_a_folder_and_a_missing_key() {
    let (_root, drive) = drive();
    verbs::put_bytes(&drive, "d/x", b"hello", &PutOptions::default()).unwrap();
    let object = verbs::head(&drive, "d/x").unwrap();
    assert_eq!((object.size, object.is_folder), (5, false));
    assert!(verbs::head(&drive, "d/").unwrap().is_folder);
    assert_eq!(verbs::head(&drive, "d/none").unwrap_err().kind, OpsErrorKind::NotFound);
    assert_eq!(verbs::head(&drive, "e/").unwrap_err().kind, OpsErrorKind::NotFound);
}

#[test]
fn the_kinds_have_stable_words_and_every_drive_error_has_a_kind() {
    let words: Vec<&str> = OpsErrorKind::ALL.iter().map(|k| k.as_str()).collect();
    assert_eq!(
        words,
        ["usage", "try_later", "denied", "not_found", "conflict", "storage_full", "unsupported", "io", "cancelled", "integrity", "limit", "other"]
    );
    let json = serde_json::to_string(&OpsErrorKind::StorageFull).unwrap();
    assert_eq!(json, "\"storage_full\"");
    let service = |status: u16, code: &str, retry: Option<u64>| {
        OpsError::from(DriveError::service(ServiceError {
            status,
            code: code.into(),
            retry_after: retry,
            ..ServiceError::default()
        }))
    };
    assert_eq!(service(403, "AccessDenied", None).kind, OpsErrorKind::Denied);
    assert_eq!(service(404, "NoSuchKey", None).kind, OpsErrorKind::NotFound);
    assert_eq!(service(412, "PreconditionFailed", None).kind, OpsErrorKind::Conflict);
    assert_eq!(service(507, "", None).kind, OpsErrorKind::StorageFull);
    assert_eq!(service(400, "QuotaExceeded", None).kind, OpsErrorKind::StorageFull);
    let busy = service(503, "SlowDown", Some(30));
    assert_eq!((busy.kind, busy.retry_after, busy.status), (OpsErrorKind::TryLater, Some(30), Some(503)));
    let cases: Vec<(DriveError, OpsErrorKind)> = vec![
        (DriveError::NotFound { key: "k".into() }, OpsErrorKind::NotFound),
        (DriveError::Denied { message: "m".into() }, OpsErrorKind::Denied),
        (DriveError::Locked { drive: "d".into() }, OpsErrorKind::Denied),
        (DriveError::Transport("t".into()), OpsErrorKind::TryLater),
        (DriveError::Io("i".into()), OpsErrorKind::Io),
        (DriveError::Unsupported("u".into()), OpsErrorKind::Unsupported),
        (DriveError::Conflict { key: "k".into() }, OpsErrorKind::Conflict),
        (DriveError::Corrupt { key: "k".into(), reason: "r".into() }, OpsErrorKind::Integrity),
        (DriveError::Cancelled, OpsErrorKind::Cancelled),
        (DriveError::Protocol("p".into()), OpsErrorKind::Other),
        (DriveError::InvalidConfig("c".into()), OpsErrorKind::Usage),
    ];
    for (error, kind) in cases {
        assert_eq!(OpsError::from(error).kind, kind);
    }
}

#[test]
fn an_io_error_keeps_its_meaning() {
    use std::io::{Error, ErrorKind};
    for (kind, want) in [
        (ErrorKind::NotFound, OpsErrorKind::NotFound),
        (ErrorKind::PermissionDenied, OpsErrorKind::Denied),
        (ErrorKind::AlreadyExists, OpsErrorKind::Conflict),
        (ErrorKind::StorageFull, OpsErrorKind::StorageFull),
        (ErrorKind::TimedOut, OpsErrorKind::TryLater),
        (ErrorKind::BrokenPipe, OpsErrorKind::Io),
    ] {
        assert_eq!(OpsError::from(Error::from(kind)).kind, want);
    }
    assert_eq!(OpsError::from(crate::ctl::Stopped::io()).kind, OpsErrorKind::Cancelled);
}
