//! Saves and scans of a folder that somebody else writes into too.

use azul_storage::{ByteRange, ListPage, ListRequest, LocalDrive};

use super::*;
use crate::testing::TempDir;

const KEY: &str = "d/a.json";

/// Joins the two versions; `?` is a file that does not read yet.
fn join(_key: &str, base: Option<&[u8]>, mine: &[u8], theirs: &[u8]) -> Merged {
    if theirs.contains(&b'?') {
        return Merged::Unreadable;
    }
    if theirs == b"both" {
        return Merged::Two {
            bytes: mine.to_vec(),
            other_key: String::from("d/other.json"),
            other: theirs.to_vec(),
        };
    }
    Merged::One([base.unwrap_or(b"-"), b"+", mine, b"+", theirs].concat())
}

fn all(_key: &str) -> bool {
    true
}

fn put(key: &str, bytes: &[u8]) -> Write {
    Write::Put { key: key.into(), bytes: bytes.to_vec() }
}

fn delete(key: &str) -> Write {
    Write::Delete { key: key.into() }
}

fn run(drive: &dyn Drive, known: &mut Known, batch: Vec<Write>) -> (Saved, Vec<Change>) {
    let saved = save(drive, known.checked(batch, &WriteQueue::new(), all), join);
    let changes = known.landed(&saved);
    (saved, changes)
}

fn look_at(drive: &dyn Drive, known: &mut Known) -> Vec<Change> {
    let found = scan(drive, &["d/"], all, &known.stamps()).expect("a scan");
    known.take(found, |f| !f.bytes.contains(&b'?'))
}

#[test]
fn a_save_over_an_unchanged_file_goes_in_and_a_changed_one_is_merged() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let mut known = Known::new();
    let (saved, changes) = run(&drive, &mut known, vec![put(KEY, b"1")]);
    assert!(saved.failed.is_empty() && changes.is_empty());
    run(&drive, &mut known, vec![put(KEY, b"2")]);
    assert_eq!(drive.get(KEY).unwrap(), b"2");
    drive.put(KEY, b"x").unwrap();
    let (_, changes) = run(&drive, &mut known, vec![put(KEY, b"3")]);
    assert_eq!(drive.get(KEY).unwrap(), b"2+3+x");
    assert_eq!(changes.len(), 1);
    assert_eq!((changes[0].base.as_deref(), changes[0].now.as_deref()), (Some(&b"3"[..]), Some(&b"2+3+x"[..])));
    assert_eq!(known.bytes(KEY), Some(&b"2+3+x"[..]));
}

#[test]
fn a_file_changed_outside_is_not_deleted_and_a_deleted_one_is_written_again() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let mut known = Known::new();
    run(&drive, &mut known, vec![put(KEY, b"1")]);
    drive.put(KEY, b"x").unwrap();
    let (_, changes) = run(&drive, &mut known, vec![delete(KEY)]);
    assert_eq!(drive.get(KEY).unwrap(), b"x");
    assert_eq!(changes[0].now.as_deref(), Some(&b"x"[..]));
    drive.delete(KEY).unwrap();
    run(&drive, &mut known, vec![put(KEY, b"2")]);
    assert_eq!(drive.get(KEY).unwrap(), b"2");
    assert_eq!(known.former(KEY), Some(&b"x"[..]));
    let (_, changes) = run(&drive, &mut known, vec![delete(KEY)]);
    assert!(changes.is_empty() && drive.get(KEY).is_err());
}

#[test]
fn a_delete_waits_for_the_write_it_follows() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let mut known = Known::new();
    run(&drive, &mut known, vec![put(KEY, b"1")]);
    known.delete_after(KEY.into(), "../bad".into());
    let (saved, _) = run(&drive, &mut known, vec![delete(KEY), put("../bad", b"1")]);
    assert_eq!(saved.failed.len(), 2, "the write failed, so the old file stays");
    assert_eq!(drive.get(KEY).unwrap(), b"1");
    known.delete_after(KEY.into(), "d/b.json".into());
    let (saved, _) = run(&drive, &mut known, vec![delete(KEY), put("d/b.json", b"1")]);
    assert!(saved.failed.is_empty() && drive.get(KEY).is_err());
}

/// The write of the new file failed in an earlier batch and waits for its retry: the old file, which
/// holds the content alone, is not deleted by a batch that does not have that write.
#[test]
fn a_delete_waits_for_a_write_that_failed_in_an_earlier_batch() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let mut known = Known::new();
    run(&drive, &mut known, vec![put(KEY, b"1")]);
    let mut queue = WriteQueue::new();
    queue.put("d/b.json".into(), b"1".to_vec());
    let batch = queue.take().expect("the write");
    queue.finish(vec![(batch[0].clone(), "the disk is full".into())]);
    known.delete_after(KEY.into(), "d/b.json".into());
    queue.delete(KEY.into());
    let batch = queue.take().expect("the delete");
    let saved = save(&drive, known.checked(batch, &queue, all), join);
    assert_eq!(saved.failed.len(), 1);
    assert_eq!(drive.get(KEY).unwrap(), b"1");
    queue.finish(saved.failed);
    queue.retry();
    let batch = queue.take().expect("both");
    let saved = save(&drive, known.checked(batch, &queue, all), join);
    assert!(saved.failed.is_empty(), "{:?}", saved.failed);
    assert!(drive.get(KEY).is_err() && drive.get("d/b.json").is_ok());
}

#[test]
fn a_half_written_file_is_waited_for_and_a_damaged_one_is_put_aside() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let mut known = Known::new();
    run(&drive, &mut known, vec![put(KEY, b"1")]);
    drive.put(KEY, b"ha?").unwrap();
    assert!(look_at(&drive, &mut known).is_empty(), "nothing is taken from it");
    let (saved, _) = run(&drive, &mut known, vec![put(KEY, b"2")]);
    assert_eq!(saved.failed.len(), 1);
    assert_eq!(drive.get(KEY).unwrap(), b"ha?", "not written over");
    // The other program is done: both are in.
    drive.put(KEY, b"half").unwrap();
    run(&drive, &mut known, vec![put(KEY, b"2")]);
    assert_eq!(drive.get(KEY).unwrap(), b"1+2+half");
    // It never gets done: the bytes stay under a name of their own.
    drive.put(KEY, b"bro?").unwrap();
    for _ in 0..3 {
        let (saved, _) = run(&drive, &mut known, vec![put(KEY, b"3")]);
        assert_eq!(saved.failed.len(), 1, "a few quick edits are no reason to give up on it");
    }
    let long_ago = Instant::now().checked_sub(PATIENCE).expect("a machine that is up for a minute");
    known.stuck.get_mut(KEY).expect("waited for").1 = long_ago;
    let (saved, _) = run(&drive, &mut known, vec![put(KEY, b"3")]);
    assert!(saved.failed.is_empty(), "{:?}", saved.failed);
    let copies = saved.copies;
    assert_eq!(drive.get(KEY).unwrap(), b"3");
    assert_eq!(drive.get(&copies[0]).unwrap(), b"bro?");
}

#[test]
fn the_version_that_lost_gets_a_file_of_its_own_and_replaces_none() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let mut known = Known::new();
    drive.put(KEY, b"both").unwrap();
    drive.put("d/other.json", b"somebody's").unwrap();
    let (saved, _) = run(&drive, &mut known, vec![put(KEY, b"1")]);
    assert_eq!(saved.copies, ["d/other (2).json"]);
    assert_eq!(drive.get("d/other.json").unwrap(), b"somebody's");
    assert_eq!(drive.get("d/other (2).json").unwrap(), b"both");
}

#[test]
fn a_scan_reads_what_changed_and_takes_a_file_for_gone_at_the_second_look() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let mut known = Known::new();
    drive.put("d/a.json", b"1").unwrap();
    drive.put("d/b.json", b"1").unwrap();
    assert_eq!(look_at(&drive, &mut known).len(), 2);
    assert!(look_at(&drive, &mut known).is_empty());
    // The same size within the same second.
    drive.put("d/a.json", b"2").unwrap();
    let changes = look_at(&drive, &mut known);
    assert_eq!((changes.len(), changes[0].base.as_deref()), (1, Some(&b"1"[..])));
    drive.delete("d/b.json").unwrap();
    assert!(look_at(&drive, &mut known).is_empty());
    assert!(known.look_again());
    let changes = look_at(&drive, &mut known);
    assert_eq!((changes[0].key.as_str(), changes[0].now.as_ref()), ("d/b.json", None));
    // A folder that is not there at all is a missing disk, not a folder of deleted files.
    std::fs::remove_dir_all(dir.0.join("d")).unwrap();
    assert!(scan(&drive, &["d/"], all, &known.stamps()).is_err());
    assert!(known.bytes("d/a.json").is_some());
}

/// Another device that writes the file between the look and the write, the first `left` times.
struct Busy {
    drive: LocalDrive,
    left: std::sync::Mutex<u32>,
}

impl Drive for Busy {
    fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
        self.drive.list(request)
    }
    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        self.drive.get(key)
    }
    fn get_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
        self.drive.get_range(key, range)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DriveError> {
        self.drive.put(key, bytes)
    }
    fn delete(&self, key: &str) -> Result<(), DriveError> {
        self.drive.delete(key)
    }
    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        self.drive.head(key)
    }
    fn put_if(&self, key: &str, bytes: &[u8], condition: &Precondition) -> Result<Option<String>, DriveError> {
        let mut left = self.left.lock().unwrap();
        if *left > 0 {
            *left -= 1;
            self.drive.put(key, format!("x{left}").as_bytes())?;
        }
        self.drive.put_if(key, bytes, condition)
    }
}

#[test]
fn a_change_between_the_look_and_the_write_is_merged_too() {
    let dir = TempDir::create();
    let drive = Busy { drive: LocalDrive::new(&dir.0), left: std::sync::Mutex::new(3) };
    let mut known = Known::new();
    let (saved, _) = run(&drive, &mut known, vec![put(KEY, b"1")]);
    assert!(saved.failed.is_empty(), "{:?}", saved.failed);
    assert_eq!(drive.get(KEY).unwrap(), b"-+1+x0");
}

#[test]
fn the_copies_of_every_sync_tool_are_known_by_name() {
    let id = "0b0f6f2e-5b8e-4c43-9a57-3f1f0d6f4b1a";
    for name in [
        " (conflict laptop 2026-12-21).json",
        " (Ann's conflicted copy 2026-12-21).json",
        ".sync-conflict-20261221-101112-ABCDEFG.json",
        "-LAPTOP.json",
        " (1).json",
        " 2.json",
        "~HEAD.json",
        "_conf(1).json",
    ] {
        assert!(is_copy_name(&format!("{id}{name}"), id, ".json"), "{name}");
    }
    assert!(!is_copy_name(&format!("{id}.json"), id, ".json"));
    assert!(!is_copy_name(&format!("{id}a.json"), id, ".json"));
    assert!(!is_copy_name("list.txt", "list", ".json"));
}

#[test]
fn a_derived_id_is_a_uuid_and_depends_on_every_part() {
    let id = derived_id(&[b"a", b"b"]);
    assert!(azul_storage::ids::is_uuid(&id));
    assert_eq!(id, derived_id(&[b"a", b"b"]));
    assert_ne!(id, derived_id(&[b"ab", b""]));
}
