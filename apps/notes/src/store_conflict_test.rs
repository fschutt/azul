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
