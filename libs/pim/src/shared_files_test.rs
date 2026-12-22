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

fn kind(key: &str, bytes: &[u8]) -> Kind {
    if bytes.contains(&b'?') {
        Kind::Unreadable
    } else if is_copy_name(key, "d/a", ".json") {
        Kind::CopyOf(KEY.into())
    } else {
        Kind::File
    }
}

fn put(key: &str, bytes: &[u8]) -> Write {
    Write::Put { key: key.into(), bytes: bytes.to_vec() }
}

fn delete(key: &str) -> Write {
    Write::Delete { key: key.into() }
}

fn run(drive: &dyn Drive, known: &mut Known, batch: Vec<Write>) -> (Saved, Vec<Change>) {
    let saved = save(drive, known.checked(batch, &WriteQueue::new(), all), join);
    let changes = known.landed(&saved, kind);
    (saved, changes)
}

fn look_at(drive: &dyn Drive, known: &mut Known) -> Vec<Change> {
    let found = scan(drive, &["d/"], all, &known.stamps()).expect("a scan");
    known.take(found, kind)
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

/// A file with a line.
const ONE: &[u8] = b"{\n  \"a\": 1\n}\n";

#[test]
fn a_delete_waits_for_the_write_it_follows() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let mut known = Known::new();
    run(&drive, &mut known, vec![put(KEY, ONE)]);
    known.delete_for(KEY.into(), "../bad".into());
    let (saved, _) = run(&drive, &mut known, vec![delete(KEY), put("../bad", ONE)]);
    assert_eq!(saved.failed.len(), 2, "the write failed, so the old file stays");
    assert_eq!(lineage::text_of(&drive.get(KEY).unwrap()), ONE);
    known.delete_for(KEY.into(), "d/b.json".into());
    let (saved, _) = run(&drive, &mut known, vec![delete(KEY), put("d/b.json", ONE)]);
    assert!(saved.failed.is_empty() && drive.get(KEY).is_err());
}

/// The write of the new file failed in an earlier batch and waits for its retry: the old file, which
/// holds the content alone, is not deleted by a batch that does not have that write.
#[test]
fn a_delete_waits_for_a_write_that_failed_in_an_earlier_batch() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let mut known = Known::new();
    run(&drive, &mut known, vec![put(KEY, ONE)]);
    let mut queue = WriteQueue::new();
    queue.put("d/b.json".into(), ONE.to_vec());
    let batch = queue.take().expect("the write");
    queue.finish(vec![(batch[0].clone(), "the disk is full".into())]);
    known.delete_for(KEY.into(), "d/b.json".into());
    queue.delete(KEY.into());
    let batch = queue.take().expect("the delete");
    let saved = save(&drive, known.checked(batch, &queue, all), join);
    assert_eq!(saved.failed.len(), 1);
    assert_eq!(lineage::text_of(&drive.get(KEY).unwrap()), ONE);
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

/// The undo of a first import: the folder is empty afterwards, and that is no disk that is away.
#[test]
fn files_this_program_took_away_are_gone_at_once_and_an_empty_folder_is_written_to() {
    let dir = TempDir::new("shared-removed");
    let drive = LocalDrive::new(dir.path());
    let mut known = Known::new();
    for key in ["d/a.json", "d/b.json"] {
        drive.put(key, b"imported").unwrap();
    }
    assert_eq!(look_at(&drive, &mut known).len(), 2);
    let keys: Vec<String> = ["d/a.json", "d/b.json", "d/never-seen.json"].map(String::from).to_vec();
    for key in &keys[..2] {
        drive.delete(key).unwrap();
    }
    assert!(scan(&drive, &["d/"], all, &known.stamps()).is_err(), "a scan alone cannot tell");
    let changes = known.removed(&keys);
    assert_eq!(changes.iter().map(|c| (c.key.as_str(), c.now.is_none())).collect::<Vec<_>>(), [("d/a.json", true), ("d/b.json", true)]);
    assert!(known.keys().next().is_none() && !known.look_again());
    assert!(scan(&drive, &["d/"], all, &known.stamps()).is_ok_and(|s| s.is_empty()));
    let (saved, _) = run(&drive, &mut known, vec![put("d/new.json", b"dentist")]);
    assert!(saved.failed.is_empty(), "{:?}", saved.failed);
    assert_eq!(drive.get("d/new.json").unwrap(), b"dentist");
    // one that comes back is a new file
    drive.put("d/a.json", b"again").unwrap();
    assert!(look_at(&drive, &mut known).iter().any(|c| c.key == "d/a.json" && c.now.is_some()));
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

/// A JSON file with one value, as the apps write them.
fn json(value: &str) -> Vec<u8> {
    format!("{{\n  \"value\": \"{value}\"\n}}").into_bytes()
}

fn value(bytes: &[u8]) -> String {
    let v: serde_json::Value = serde_json::from_slice(bytes).expect("a file");
    v["value"].as_str().unwrap_or_default().to_string()
}

/// Joins the values and says against what.
fn join_json(_key: &str, base: Option<&[u8]>, mine: &[u8], theirs: &[u8]) -> Merged {
    let base = base.map_or("-".to_string(), value);
    Merged::One(json(&format!("{base}+{}+{}", value(mine), value(theirs))))
}

#[test]
fn every_written_file_says_what_it_was_made_from() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let (mut x, mut y) = (Known::new(), Known::new());
    let save_one = |known: &mut Known, text: &str| {
        let saved = save(&drive, known.checked(vec![put(KEY, &json(text))], &WriteQueue::new(), all), join_json);
        assert!(saved.failed.is_empty(), "{:?}", saved.failed);
        known.landed(&saved, kind)
    };
    save_one(&mut x, "one");
    look_at(&drive, &mut y);
    save_one(&mut x, "two");
    let one = y.bytes(KEY).expect("read").to_vec();
    let two = drive.get(KEY).unwrap();
    assert_eq!(lineage::relate(&lineage::version_of(&two), &lineage::version_of(&one)), Relation::Newer);
    // y writes from what it read: the merge has the right base, and the file names all three.
    let changes = save_one(&mut y, "why");
    assert_eq!(value(&drive.get(KEY).unwrap()), "one+why+two");
    assert_eq!(changes.len(), 1);
    let all_three = lineage::version_of(&drive.get(KEY).unwrap());
    assert!(lineage::version_of(&one).is_before(&all_three) && lineage::version_of(&two).is_before(&all_three));
    // An old file that is put back has nothing to add.
    look_at(&drive, &mut x);
    drive.put(KEY, &one).unwrap();
    let changes = look_at(&drive, &mut x);
    assert!(changes[0].old);
}

#[test]
fn a_version_beside_the_own_one_is_merged_against_the_one_both_were_made_from() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let mut known = Known::new();
    let write = |known: &mut Known, text: &str| {
        let saved = save(&drive, known.checked(vec![put(KEY, &json(text))], &WriteQueue::new(), all), join_json);
        known.landed(&saved, kind);
    };
    write(&mut known, "one");
    let one = lineage::version_of(&drive.get(KEY).unwrap());
    write(&mut known, "mine");
    // The other device wrote from the same version, and a sync tool gave its file the name.
    drive.put(KEY, &lineage::made_from(&json("theirs"), &one.line)).unwrap();
    let changes = look_at(&drive, &mut known);
    assert_eq!(changes[0].base.as_deref().map(value).as_deref(), Some("one"));
}

#[test]
fn a_copy_goes_only_when_the_file_says_that_it_was_made_from_it() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let mut known = Known::new();
    let write = |known: &mut Known, text: &str| {
        let saved = save(&drive, known.checked(vec![put(KEY, &json(text))], &WriteQueue::new(), all), join_json);
        known.landed(&saved, kind);
    };
    write(&mut known, "mine");
    let mine = drive.get(KEY).unwrap();
    drive.put("d/a (conflict x).json", &mine).unwrap();
    let changes = look_at(&drive, &mut known);
    assert!(changes[0].old && changes[0].copy_of.as_deref() == Some(KEY));
    assert!(known.finished_copies().is_empty(), "the file is the same version: the other one may still come");
    assert!(known.has_copy(KEY));
    drive.put(KEY, &json("theirs")).unwrap();
    look_at(&drive, &mut known);
    assert!(known.finished_copies().is_empty(), "their file says nothing of it");
    write(&mut known, "both");
    assert_eq!(known.finished_copies(), ["d/a (conflict x).json"]);
}

#[test]
fn nothing_is_written_into_a_folder_that_is_away() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let mut known = Known::new();
    run(&drive, &mut known, vec![put(KEY, b"1"), put("d/b.json", b"1")]);
    std::fs::rename(dir.0.join("d"), dir.0.join("away")).unwrap();
    std::fs::create_dir(dir.0.join("d")).unwrap();
    let (saved, _) = run(&drive, &mut known, vec![put(KEY, b"2")]);
    assert_eq!(saved.failed.len(), 1);
    assert_eq!(std::fs::read_dir(dir.0.join("d")).unwrap().count(), 0);
    std::fs::remove_dir(dir.0.join("d")).unwrap();
    std::fs::rename(dir.0.join("away"), dir.0.join("d")).unwrap();
    let (saved, _) = run(&drive, &mut known, vec![put(KEY, b"2")]);
    assert!(saved.failed.is_empty());
}

#[test]
fn a_file_the_app_cannot_read_is_not_known_to_it_after_a_delete() {
    let dir = TempDir::create();
    let drive = LocalDrive::new(&dir.0);
    let mut known = Known::new();
    run(&drive, &mut known, vec![put(KEY, b"1")]);
    drive.put(KEY, b"a newer app's?").unwrap();
    let (_, changes) = run(&drive, &mut known, vec![delete(KEY)]);
    assert!(changes.is_empty() && known.bytes(KEY).is_none());
    let (saved, _) = run(&drive, &mut known, vec![put(KEY, b"1")]);
    assert_eq!(saved.failed.len(), 1, "the undo of the delete does not write over it");
}
