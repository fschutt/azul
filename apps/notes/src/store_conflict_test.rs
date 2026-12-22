//! A note's file that changed on the drive since the app read it: the save keeps that text as a version.

use azul_storage::LocalDrive;

use super::*;

/// A folder of its own under the system's temp folder, removed at the end.
struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!("aznotes-conflict-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp folder");
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const KEY: &str = "notes/Work/a.md";

fn save(base: &str, text: &str) -> Job {
    Job::Save(SaveJob {
        id: "a".to_string(),
        key: KEY.to_string(),
        text: text.to_string(),
        base: base.to_string(),
        generation: 1,
        old_key: None,
        move_assets: None,
        version: None,
    })
}

fn versions(drive: &LocalDrive) -> Vec<Version> {
    match run_job(drive, Job::History { id: "a".to_string() }) {
        Outcome::History { versions, .. } => versions,
        other => panic!("a history answers History: {other:?}"),
    }
}

#[test]
fn a_text_written_elsewhere_is_a_version_before_it_is_written_over() {
    let temp = Temp::new("other");
    let drive = LocalDrive::new(&temp.0);
    let first = run_job(&drive, save("", "one"));
    assert!(matches!(first, Outcome::Saved { result: Ok(()), other_kept: false, .. }), "{first:?}");
    drive.put(KEY, b"from the phone").expect("another device's edit");
    let second = run_job(&drive, save("one", "two"));
    assert!(matches!(second, Outcome::Saved { result: Ok(()), other_kept: true, .. }), "{second:?}");
    assert_eq!(drive.get(KEY).expect("the note"), b"two");
    let kept = versions(&drive);
    assert_eq!(kept.len(), 1);
    assert_eq!(drive.get(&kept[0].key).expect("the version"), b"from the phone");
}

#[test]
fn a_file_the_app_knows_is_written_over_without_a_version() {
    let temp = Temp::new("known");
    let drive = LocalDrive::new(&temp.0);
    let _ = run_job(&drive, save("", "one"));
    let second = run_job(&drive, save("one", "two"));
    assert!(matches!(second, Outcome::Saved { result: Ok(()), other_kept: false, .. }), "{second:?}");
    assert!(versions(&drive).is_empty());
}

/// The stamps count whole seconds: a version of that second, and the version this very save writes, stay what
/// they are, and the other text gets a key of its own.
#[test]
fn two_texts_of_one_second_are_both_kept() {
    let temp = Temp::new("second");
    let drive = LocalDrive::new(&temp.0);
    drive.put(KEY, b"from the phone").expect("another device's edit");
    let time = drive.head(KEY).expect("the note").modified.expect("its date");
    let taken = model::history_key("a", time - 1);
    drive.put(&taken, b"an older version").expect("a version");
    let mut job = match save("one", "two") {
        Job::Save(job) => job,
        other => panic!("a save: {other:?}"),
    };
    job.version = Some(model::history_key("a", time));
    let saved = run_job(&drive, Job::Save(job));
    assert!(matches!(saved, Outcome::Saved { result: Ok(()), other_kept: true, .. }), "{saved:?}");
    let mut texts: Vec<Vec<u8>> = versions(&drive).iter().map(|v| drive.get(&v.key).expect("a version")).collect();
    texts.sort();
    assert_eq!(texts, [b"an older version".to_vec(), b"from the phone".to_vec(), b"two".to_vec()]);
}

/// A page whose notebook was renamed is written to its new place; what another device wrote to the old one is kept.
#[test]
fn a_moved_page_keeps_the_text_written_elsewhere_at_its_old_place() {
    let temp = Temp::new("moved");
    let drive = LocalDrive::new(&temp.0);
    drive.put(KEY, b"from the phone").expect("another device's edit");
    let mut job = match save("one", "two") {
        Job::Save(job) => job,
        other => panic!("a save: {other:?}"),
    };
    job.key = "notes/Home/a.md".to_string();
    job.old_key = Some(KEY.to_string());
    let saved = run_job(&drive, Job::Save(job));
    assert!(matches!(saved, Outcome::Saved { result: Ok(()), other_kept: true, .. }), "{saved:?}");
    assert_eq!(drive.get(&versions(&drive)[0].key).expect("the version"), b"from the phone");
    assert_eq!(drive.get("notes/Home/a.md").expect("the page"), b"two");
    assert!(drive.get(KEY).is_err());
}

/// Two devices moved the page to one notebook, each with an edit: the later one keeps the other's text.
#[test]
fn a_page_moved_onto_another_devices_copy_keeps_that_text() {
    let temp = Temp::new("moved-onto");
    let drive = LocalDrive::new(&temp.0);
    let _ = run_job(&drive, save("", "one"));
    drive.put("notes/Home/a.md", b"moved on the phone").expect("the other device's move");
    let mut job = match save("one", "two") {
        Job::Save(job) => job,
        other => panic!("a save: {other:?}"),
    };
    job.key = "notes/Home/a.md".to_string();
    job.old_key = Some(KEY.to_string());
    let saved = run_job(&drive, Job::Save(job));
    assert!(matches!(saved, Outcome::Saved { result: Ok(()), other_kept: true, .. }), "{saved:?}");
    assert_eq!(drive.get("notes/Home/a.md").expect("the note"), b"two");
    assert!(drive.get(KEY).is_err());
    assert_eq!(drive.get(&versions(&drive)[0].key).expect("the version"), b"moved on the phone");
}

/// The disk is full after the page was written and before its version was: the page says that it is written, so that the next save does
/// not take the app's own text for another device's.
#[test]
fn a_page_whose_version_was_not_written_is_written_all_the_same() {
    let temp = Temp::new("version");
    let drive = LocalDrive::new(&temp.0);
    let mut job = match save("", "one") {
        Job::Save(job) => job,
        other => panic!("a save: {other:?}"),
    };
    // a key no file can have: its folder is the page itself
    job.version = Some(format!("{KEY}/version.md"));
    let saved = run_job(&drive, Job::Save(job));
    assert!(matches!(saved, Outcome::Saved { result: Err(_), written: true, .. }), "{saved:?}");
    let next = run_job(&drive, save("one", "two"));
    assert!(matches!(next, Outcome::Saved { result: Ok(()), other_kept: false, .. }), "{next:?}");
}
