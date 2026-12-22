use std::path::PathBuf;

use azul_storage::LocalDrive;

use super::*;
use crate::files::{run_job, FileJob, FileOutcome};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("azkit-safe-write-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("a folder");
        Self(root)
    }

    fn drive(&self) -> LocalDrive {
        LocalDrive::new(self.0.clone())
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_file_that_another_device_wrote_is_not_written_over() {
    let folder = Folder::new("changed");
    let drive = folder.drive();
    let first = write_if(&drive, "w/a.md", b"one", &Was::Absent).expect("written");
    let Landed::Written(mark) = first else { panic!("a new file: {first:?}") };
    assert_eq!(mark, Mark::of(b"one"));
    let second = write_if(&drive, "w/a.md", b"two", &Was::Known(mark)).expect("written");
    assert_eq!(second, Landed::Written(Mark::of(b"two")));
    // the other device
    drive.put("w/a.md", b"theirs").expect("written");
    let third = write_if(&drive, "w/a.md", b"three", &Was::Known(Mark::of(b"two"))).expect("looked");
    assert_eq!(third, Landed::Changed(b"theirs".to_vec()));
    assert_eq!(drive.get("w/a.md").expect("there"), b"theirs");
    // a file the app never saw
    assert_eq!(write_if(&drive, "w/a.md", b"three", &Was::Absent).expect("looked"), Landed::Changed(b"theirs".to_vec()));
    // the same content is no conflict
    assert_eq!(write_if(&drive, "w/a.md", b"theirs", &Was::Absent).expect("there"), Landed::Written(Mark::of(b"theirs")));
}

#[test]
fn a_file_that_is_gone_is_written_again() {
    let folder = Folder::new("gone");
    let drive = folder.drive();
    let landed = write_if(&drive, "w/a.md", b"mine", &Was::Known(Mark::of(b"old"))).expect("written");
    assert_eq!(landed, Landed::Written(Mark::of(b"mine")));
    assert_eq!(drive.get("w/a.md").expect("there"), b"mine");
}

#[test]
fn an_export_takes_the_next_free_name() {
    let folder = Folder::new("names");
    let drive = folder.drive();
    let key = "w/exports/My report.docx";
    assert_eq!(write_new(&drive, key, b"1").expect("written"), key);
    assert_eq!(write_new(&drive, key, b"2").expect("written"), "w/exports/My report (2).docx");
    assert_eq!(write_new(&drive, key, b"3").expect("written"), "w/exports/My report (3).docx");
    assert_eq!(write_new(&drive, key, b"2").expect("there"), "w/exports/My report (2).docx", "the same export twice is one file");
    assert_eq!(drive.get(key).expect("there"), b"1");
    assert_eq!(numbered("Makefile", 2), "Makefile (2)");
    assert_eq!(numbered("a/.hidden", 2), "a/.hidden (2)");
}

#[test]
fn the_jobs_say_what_became_of_the_file() {
    let folder = Folder::new("jobs");
    let drive = folder.drive();
    let put = |bytes: &[u8], was: Was| run_job(&drive, FileJob::PutIf { key: "w/a.md".into(), bytes: bytes.to_vec(), was });
    assert_eq!(put(b"one", Was::Absent), FileOutcome::Put { key: "w/a.md".into(), result: Ok(()) });
    assert_eq!(put(b"two", Was::Absent), FileOutcome::Changed { key: "w/a.md".into(), theirs: b"one".to_vec() });
    assert!(put(b"two", Was::Absent).error().is_some(), "a write that did not land counts as one");
    let new = |bytes: &[u8]| run_job(&drive, FileJob::PutNew { key: "w/x.pdf".into(), bytes: bytes.to_vec() });
    assert_eq!(new(b"1"), FileOutcome::Put { key: "w/x.pdf".into(), result: Ok(()) });
    assert_eq!(new(b"2"), FileOutcome::Put { key: "w/x (2).pdf".into(), result: Ok(()) });
}

#[test]
fn what_a_window_shows_is_what_its_save_compares_with() {
    let folder = Folder::new("seen");
    let drive = folder.drive();
    let seen = Seen::default();
    let write = |bytes: &[u8]| seen.write(&drive, "s/a", bytes, seen.number()).expect("an answer");
    drive.put("s/a", b"one").expect("written");
    assert!(!seen.is_current(&drive, "s/a").expect("looked"));
    // nothing was shown: a save is no save of that file
    assert_eq!(write(b"mine"), Landed::Changed(b"one".to_vec()));
    seen.saw("s/a", b"one");
    assert!(seen.is_current(&drive, "s/a").expect("looked"));
    assert!(matches!(write(b"two"), Landed::Written(_)));
    assert!(matches!(write(b"three"), Landed::Written(_)), "its own write is known");
    seen.made("s/a", b"something else");
    assert_eq!(seen.known("s/a"), Was::Known(Mark::of(b"three")), "what is known stays");
    assert!(seen.is_current(&drive, "s/none").expect("looked"), "nothing is there to be written over");
}

#[test]
fn two_writes_of_one_window_leave_the_newer_text_whichever_thread_comes_first() {
    let folder = Folder::new("order");
    let drive = folder.drive();
    let seen = Seen::default();
    let (older, newer) = (seen.number(), seen.number());
    assert!(matches!(seen.write(&drive, "s/a", b"newer", newer).expect("written"), Landed::Written(_)));
    assert_eq!(seen.write(&drive, "s/a", b"older", older).expect("answered"), Landed::Written(Mark::of(b"newer")), "no conflict, and no older text");
    assert_eq!(drive.get("s/a").expect("there"), b"newer");
    // many at once
    let seen = Arc::new(seen);
    std::thread::scope(|s| {
        for n in 0..16u64 {
            let (seen, drive) = (Arc::clone(&seen), folder.drive());
            let number = seen.number();
            s.spawn(move || assert!(matches!(seen.write(&drive, "s/a", format!("text {n}").as_bytes(), number).expect("written"), Landed::Written(_))));
        }
    });
    assert_eq!(drive.get("s/a").expect("there"), b"text 15");
    let before = seen.number();
    assert_eq!(seen.part("s/a", "s/b", before), "s/b");
    assert_eq!(seen.part("s/a", "s/c", before), "s/b", "one copy, whoever comes second");
    seen.saw("s/a", b"text 15");
    let after = seen.number();
    assert_eq!(seen.parted("s/a", before).as_deref(), Some("s/b"), "sent before the window showed the other one");
    assert_eq!(seen.parted("s/a", after), None, "the window shows that file now");
    assert_eq!(seen.part("s/a", "s/d", after), "s/d");
    seen.not_parted("s/a");
    assert_eq!(seen.parted("s/a", before), None);
}
