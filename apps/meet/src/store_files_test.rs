use azul_storage::testing::TempDir;

use super::*;

fn file(key: &str, text: &str) -> File {
    (key.to_string(), text.as_bytes().to_vec()).into()
}

/// Writes what waits as the save thread does, and takes it back as the window does.
fn round(files: &mut Files, root: &Path) -> Landed {
    let batch = files.take().expect("something waits");
    files.finish(write(root, batch))
}

/// A folder in which nothing can be written: a file stands where the data root should be.
fn blocked(dir: &TempDir) -> PathBuf {
    let root = dir.path().join("a-file");
    std::fs::write(&root, "x").unwrap();
    root
}

#[test]
fn a_file_saved_again_before_it_is_written_is_written_once_with_the_newer_bytes() {
    let dir = TempDir::new("meet-files");
    let mut files = Files::default();
    files.put(vec![file("meet/a/chat.jsonl", "1"), file("meet/rooms.json", "r")]);
    files.put(vec![file("meet/a/chat.jsonl", "12")]);
    assert_eq!(round(&mut files, dir.path()), Landed::All);
    assert_eq!(std::fs::read_to_string(dir.path().join("meet/a/chat.jsonl")).unwrap(), "12");
    assert!(files.take().is_none(), "nothing is left");
}

/// The error of a write went to the terminal: the window said "Notes saved" and the file was not there.
#[test]
fn what_does_not_land_is_said_once_kept_and_written_with_the_next_file() {
    let dir = TempDir::new("meet-files-full");
    let full = blocked(&dir);
    let mut files = Files::default();
    files.put(vec![file("meet/a/notes.md", "# Notes")]);
    assert!(matches!(round(&mut files, &full), Landed::Missing { count: 1, .. }));
    files.put(vec![file("meet/a/chat.jsonl", "1")]);
    assert_eq!(round(&mut files, &full), Landed::StillMissing);
    assert_eq!(files.missing(), 2);
    // there is room again
    let room = dir.path().join("root");
    files.put(vec![file("meet/a/chat.jsonl", "12")]);
    assert_eq!(round(&mut files, &room), Landed::All);
    assert_eq!(std::fs::read_to_string(room.join("meet/a/notes.md")).unwrap(), "# Notes");
    assert_eq!(std::fs::read_to_string(room.join("meet/a/chat.jsonl")).unwrap(), "12");
}

/// A record of another device is confirmed to it only when the file that holds it is on this disk.
#[test]
fn who_waits_for_a_file_is_told_when_it_is_on_the_disk() {
    let dir = TempDir::new("meet-files-told");
    let done = Arc::new(AtomicU64::new(0));
    let chat = |number| File { key: "meet/a/chat.jsonl".to_string(), bytes: b"1".to_vec(), written: Some((done.clone(), number)) };
    let mut files = Files::default();
    files.put(vec![chat(1)]);
    let first = files.take().expect("a batch");
    files.put(vec![chat(2)]);
    assert!(files.take().is_none(), "one batch at a time");
    assert_eq!(files.finish(write(dir.path(), first)), Landed::All);
    assert_eq!(done.load(Ordering::Acquire), 1, "the second is not written yet");
    assert!(matches!(round(&mut files, &blocked(&dir)), Landed::Missing { .. }));
    assert_eq!(done.load(Ordering::Acquire), 1);
    files.put(Vec::new());
    assert_eq!(round(&mut files, dir.path()), Landed::All);
    assert_eq!(done.load(Ordering::Acquire), 2, "the try that worked counts");
}

/// The window went in the middle of a write, and what was queued behind it was gone.
#[test]
fn the_window_closes_when_everything_landed() {
    let dir = TempDir::new("meet-files-close");
    let mut files = Files::default();
    assert_eq!(files.close(), MainClose::Close);
    files.put(vec![file("meet/a/chat.jsonl", "1")]);
    assert_eq!(files.close(), MainClose::Wait);
    assert_eq!(round(&mut files, dir.path()), Landed::All);
    assert_eq!(files.held(), Some(MainClose::Close));
}

#[test]
fn a_disk_that_stays_full_holds_the_window_once_and_not_for_ever() {
    let dir = TempDir::new("meet-files-close-full");
    let full = blocked(&dir);
    let mut files = Files::default();
    files.put(vec![file("meet/a/chat.jsonl", "1")]);
    let _said = round(&mut files, &full);
    assert_eq!(files.close(), MainClose::Wait, "it is tried once more");
    let _said = round(&mut files, &full);
    assert_eq!(files.held(), Some(MainClose::Tell));
    // a call goes on writing: the second close waits for that write, and then goes
    files.put(vec![file("meet/a/transcript.jsonl", "2")]);
    assert_eq!(files.close(), MainClose::Wait);
    let _said = round(&mut files, &full);
    assert_eq!(files.held(), Some(MainClose::Close));
    assert_eq!(files.close(), MainClose::Close);
}
