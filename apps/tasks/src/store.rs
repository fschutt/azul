//! The files, through `azlin-storage`'s [`Drive`]: the write-behind queue every change goes
//! through, and the attachments. Reading the store and merging what other devices changed in it is
//! azlin-pim's `task_sync`.
//!
//! Every call here blocks; the app makes them on an azul `Thread`, never in a callback, so
//! a `LocalDrive` today and an `S3Drive` later are the same to it.
//!
//! The queue keeps one write per key (a newer write of a key replaces the older one) and
//! hands out one batch at a time: the batch in flight finishes before the next starts, so
//! two writes of one task can never land out of order. A write that fails is kept aside
//! for a retry (the status bar's sync button), unless a newer write of its key came since.
// `DriveError` is the storage crate's (168 bytes): these functions only pass it on.
#![allow(clippy::result_large_err)]

use std::{
    fs,
    path::{Path, PathBuf},
};

use azul_storage::{Drive, DriveError};

/// Listing the store and naming what cannot be read is the task store's, shared with every To-Do bar
/// (DEDUP_EDITORS B12).
pub use azul_pim::task_store::{all_keys, Skipped, PAGE_SIZE};
use azul_pim::task_sync::{PREFIX, TRASH};

// ==== The write queue ====

/// The write-behind queue (one write per key, one batch in flight, failures kept for a retry)
/// and its batch runner are the PIM apps' one queue: AzCalendar writes through it too.
pub use azul_pim::{
    shared_files::{put_beside, save, Checked, Saved},
    write_queue::{CloseHold, MainClose, Write, WriteQueue},
};

// ==== Attachments ====

/// Copies the file at `path` to `key`, or beside it when another file has that name; returns its
/// name there and its size.
pub fn attach_file(drive: &dyn Drive, key: &str, path: &Path) -> Result<(String, u64), DriveError> {
    let bytes = fs::read(path).map_err(|e| DriveError::Io(format!("{}: {e}", path.display())))?;
    let key = put_beside(drive, key, &bytes)?;
    let name = azul_storage::key::last_segment(&key).to_string();
    Ok((name, u64::try_from(bytes.len()).unwrap_or(u64::MAX)))
}

/// Fetches `key` into the folder `dir` (made if missing), under its own name; returns the
/// file's path.
pub fn fetch_file(drive: &dyn Drive, key: &str, dir: &Path) -> Result<PathBuf, DriveError> {
    let name = azul_storage::key::safe_file_name(key).ok_or_else(|| DriveError::InvalidKey {
        key: key.to_string(),
        reason: "it has no file name",
    })?;
    let bytes = drive.get(key)?;
    fs::create_dir_all(dir).map_err(|e| DriveError::Io(format!("{}: {e}", dir.display())))?;
    let path = dir.join(name);
    fs::write(&path, bytes).map_err(|e| DriveError::Io(format!("{}: {e}", path.display())))?;
    Ok(path)
}

/// Moves every file under the folder `from` to the folder `to` (a task's attachments when
/// the task moves to another list), or the one file `from` to `to`; returns how many. A file another device moved already is fine,
/// and one that is there with other bytes is not replaced (the next scan lists both).
pub fn move_files(drive: &dyn Drive, from: &str, to: &str) -> Result<usize, DriveError> {
    let mut moved = 0;
    let keys = if from.ends_with('/') { all_keys(drive, from, PAGE_SIZE)? } else { vec![from.to_string()] };
    for key in keys {
        let bytes = match drive.get(&key) {
            Ok(bytes) => bytes,
            Err(DriveError::NotFound { .. }) => continue,
            Err(e) => return Err(e),
        };
        let target = format!("{to}{}", &key[from.len()..]);
        match drive.get(&target) {
            Ok(there) if there != bytes => {
                put_beside(drive, &beside(&target, " (conflict)"), &bytes)?;
            }
            Ok(_) => {}
            Err(DriveError::NotFound { .. }) => drive.put(&target, &bytes)?,
            Err(e) => return Err(e),
        }
        drive.delete(&key)?;
        moved += 1;
    }
    Ok(moved)
}

/// `key` with `label` between its name and its suffix.
fn beside(key: &str, label: &str) -> String {
    let dot = key.rfind('.').filter(|dot| !key[*dot..].contains('/')).unwrap_or(key.len());
    format!("{}{label}{}", &key[..dot], &key[dot..])
}

/// How long a deleted attachment stays in the trash, seconds: a device that was away so long may bring its
/// task back.
const TRASH_KEEPS: u64 = 30 * 24 * 60 * 60;

/// The place of `key` (a file or a folder of `tasks/`) in the trash.
fn in_trash(key: &str) -> String {
    format!("{TRASH}{}", key.strip_prefix(PREFIX).unwrap_or(key))
}

/// Puts the attachments of a deleted task, every file under its folder `prefix`, into the trash; returns
/// how many. None when the task is there: another device edited it, and it keeps its files.
/// A `prefix` that is no folder is one file, which goes.
pub fn delete_files(drive: &dyn Drive, prefix: &str) -> Result<usize, DriveError> {
    if !prefix.ends_with('/') {
        return move_files(drive, prefix, &in_trash(prefix));
    }
    match drive.head(&format!("{}.json", prefix.trim_end_matches('/'))) {
        Err(DriveError::NotFound { .. }) => {}
        Err(e) => return Err(e),
        Ok(_) => return Ok(0),
    }
    move_files(drive, prefix, &in_trash(prefix))
}

/// Deletes what is in the trash for longer than [`TRASH_KEEPS`]; returns how many files. A file whose age
/// the drive does not know stays, and one that `wanted` says belongs to a task that is there.
pub fn empty_trash(drive: &dyn Drive, now: u64, wanted: impl Fn(&str) -> bool) -> Result<usize, DriveError> {
    let mut gone = 0;
    for file in azul_storage::ops::list_all_paged(drive, TRASH, PAGE_SIZE)? {
        if file.modified.is_some_and(|at| at.saturating_add(TRASH_KEEPS) < now) && !wanted(&file.key) {
            drive.delete(&file.key)?;
            gone += 1;
        }
    }
    Ok(gone)
}

#[cfg(test)]
mod tests {
    use azul_pim::{task_store::load_all, testing::TempDir, write_queue::run_batch};
    use azul_storage::LocalDrive;
    use chrono::{NaiveDate, NaiveDateTime};

    use super::*;
    use crate::model::{self, list_to_json, task_to_json, Attachment, Task, TaskList};

    const WORK: &str = "9d4c1f3a-2b7e-4d10-8f6a-51c2e7b9a0d3";
    const HOME: &str = "1a2b3c4d-0000-4000-8000-000000000001";

    fn now() -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 10, 1)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap()
    }

    fn task(id: &str, list: &str, order: i64) -> Task {
        let mut t = Task::new(id.into(), list.into(), format!("task {id}"), now());
        t.order = order;
        t
    }

    fn put_all(drive: &dyn Drive, lists: &[TaskList], tasks: &[Task]) {
        let mut q = WriteQueue::new();
        for l in lists {
            q.put(l.key(), list_to_json(l).into_bytes());
        }
        for t in tasks {
            q.put(t.key(), task_to_json(t).into_bytes());
        }
        let r = run_batch(drive, q.take().unwrap());
        assert!(r.failed.is_empty(), "{:?}", r.failed);
    }

    #[test]
    fn a_moved_task_lives_only_in_its_new_list_after_the_batch() {
        let dir = TempDir::create();
        let drive = LocalDrive::new(&dir.0);
        let lists = vec![
            TaskList::new(WORK.into(), "Work".into(), 1),
            TaskList::new(HOME.into(), "Home".into(), 2),
        ];
        let mut t = task("mover", WORK, 1);
        put_all(&drive, &lists, &[t.clone()]);
        let old_key = t.key();
        t.list = HOME.into();
        let mut q = WriteQueue::new();
        q.delete(old_key);
        q.put(t.key(), task_to_json(&t).into_bytes());
        let r = run_batch(&drive, q.take().unwrap());
        assert_eq!(r.done.len(), 2);
        let loaded = load_all(&drive).unwrap();
        assert_eq!(loaded.tasks.len(), 1);
        assert_eq!(loaded.tasks[0].list, HOME);
    }

    #[test]
    fn an_attachment_is_stored_next_to_its_task_and_comes_back() {
        let dir = TempDir::create();
        let drive = LocalDrive::new(dir.0.join("data"));
        let source = dir.0.join("contract.pdf");
        fs::write(&source, b"%PDF-1.7 hello").unwrap();
        let key = model::attachment_key(WORK, "t1", "contract.pdf").unwrap();
        assert_eq!(attach_file(&drive, &key, &source).unwrap(), ("contract.pdf".to_string(), 14));
        assert!(dir.0.join("data/tasks").join(WORK).join("t1/contract.pdf").is_file());
        let mut t = task("t1", WORK, 1);
        t.attachments.push(Attachment {
            name: "contract.pdf".into(),
            size: 14,
        });
        put_all(&drive, &[TaskList::new(WORK.into(), "Work".into(), 1)], &[t]);
        let loaded = load_all(&drive).unwrap();
        assert_eq!(loaded.tasks[0].attachments.len(), 1, "the file is not a task");
        let out = fetch_file(&drive, &key, &dir.0.join("open")).unwrap();
        assert_eq!(fs::read(out).unwrap(), b"%PDF-1.7 hello");

        // Another file of that name does not replace it; the same one is there once.
        assert_eq!(attach_file(&drive, &key, &source).unwrap().0, "contract.pdf");
        fs::write(&source, b"another").unwrap();
        assert_eq!(attach_file(&drive, &key, &source).unwrap().0, "contract (2).pdf");
        drive.delete(&model::attachment_key(WORK, "t1", "contract (2).pdf").unwrap()).unwrap();

        // A task that is still there keeps its files.
        assert_eq!(delete_files(&drive, &model::attachments_prefix(WORK, "t1")).unwrap(), 0);
        assert!(drive.get(&key).is_ok());

        let moved = move_files(
            &drive,
            &model::attachments_prefix(WORK, "t1"),
            &model::attachments_prefix(HOME, "t1"),
        )
        .unwrap();
        assert_eq!(moved, 1);
        assert!(drive.get(&key).is_err());
        let home_key = model::attachment_key(HOME, "t1", "contract.pdf").unwrap();
        assert_eq!(drive.get(&home_key).unwrap(), b"%PDF-1.7 hello");
        // A move onto another file keeps both.
        drive.put(&key, b"other bytes").unwrap();
        let (work, home) = (model::attachments_prefix(WORK, "t1"), model::attachments_prefix(HOME, "t1"));
        assert_eq!(move_files(&drive, &work, &home).unwrap(), 1);
        assert_eq!(drive.get(&home_key).unwrap(), b"%PDF-1.7 hello");
        assert_eq!(drive.get(&format!("{home}contract (conflict).pdf")).unwrap(), b"other bytes");
        assert_eq!(delete_files(&drive, &model::attachments_prefix(HOME, "t1")).unwrap(), 2);
        assert!(drive.get(&home_key).is_err());
        // They stay in the trash for thirty days.
        let thrown = home_key.replacen("tasks/", "tasks/.trash/", 1);
        assert_eq!(drive.get(&thrown).unwrap(), b"%PDF-1.7 hello");
        let now = azul_storage::time::now_unix();
        assert_eq!(empty_trash(&drive, now + 29 * 24 * 60 * 60, |_| false).unwrap(), 0);
        assert_eq!(empty_trash(&drive, now + 31 * 24 * 60 * 60, |_| true).unwrap(), 0, "the task is back");
        assert_eq!(empty_trash(&drive, now + 31 * 24 * 60 * 60, |_| false).unwrap(), 2);
        assert!(drive.get(&thrown).is_err());
    }
}
