//! The task store in a folder other devices write into: what a scan of it or a save says is taken into
//! the lists and tasks an app shows, and what the app has to write for it goes to its queue.
//!
//! The rules, per task and per field ([`crate::task_merge`]) against the version this device read last:
//!
//! - a task changed outside only is shown as it is there; changed on both sides it is merged and saved;
//! - a task deleted on one side and edited on the other stays;
//! - a task moved to another list is one task, whichever of its files arrives first;
//! - the copies a sync tool makes of a file two devices wrote (`<id> (conflicted copy).json`) are merged
//!   into the task and removed, the ones of an attachment are listed as attachments.
//!
//! [`read`] and [`crate::shared_files::save`] block (an azul `Thread`); [`TaskFiles`] is the app's side.

use std::collections::{BTreeSet, HashMap};

use azul_storage::Drive;
use chrono::NaiveDateTime;

use crate::{
    shared_files::{is_copy_name, scan, Change, Checked, Found, Known, Saved, Scan, Stamp},
    task::{
        attachments_prefix, list_from_json, list_key, list_to_json, parse_key, settings_from_json, settings_to_json,
        task_from_json, task_key, task_to_json, unnamed_list_name, Attachment, FileError, KeyKind, Settings,
        Task, TaskList, CALENDAR_TASK_FORMAT, SETTINGS_KEY, TASKS_DIR,
    },
    task_merge::{merge_lists, merge_settings, merge_tasks, read_task},
    task_store::Skipped,
    write_queue::{Write, WriteQueue},
};

/// The prefix of the store's keys.
pub const PREFIX: &str = "tasks/";

/// Whether `key` is a file the store reads and merges: the settings, a list, a task, or a copy a sync
/// tool made of one. Attachments (a folder deeper) are not.
#[must_use]
pub fn reads(key: &str) -> bool {
    key.strip_prefix(TASKS_DIR)
        .and_then(|rest| rest.strip_prefix('/'))
        .is_some_and(|rest| rest.ends_with(".json") && rest.matches('/').count() <= 1)
}

/// What a file of the store holds.
#[derive(Debug, Clone, PartialEq)]
enum Content {
    Settings(Settings),
    List(TaskList),
    Task(Task),
    /// A task in the old To-Do bar's format: it is written back in the store's.
    OldTask(Task),
    /// A sync tool's copy of the file of this list or task.
    ListCopy(TaskList),
    TaskCopy(Task),
    /// Why it is none of these.
    Unreadable(String),
}

/// What the file `key` holds. `now` dates a task of the old format.
fn content(key: &str, bytes: &[u8], now: NaiveDateTime) -> Content {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Content::Unreadable(String::from("not text"));
    };
    if key == SETTINGS_KEY {
        return match settings_from_json(text) {
            Ok(settings) => Content::Settings(settings),
            Err(e) => Content::Unreadable(e.to_string()),
        };
    }
    let mut parts = key.rsplit('/');
    let (Some(name), Some(folder)) = (parts.next(), parts.next()) else {
        return Content::Unreadable(FileError::WrongFormat.to_string());
    };
    let why = match read_task(bytes, folder, now) {
        Ok(task) if name.strip_suffix(".json") == Some(task.id.as_str()) => {
            let old = text.contains(CALENDAR_TASK_FORMAT) && task_from_json(text).is_err();
            return if old { Content::OldTask(task) } else { Content::Task(task) };
        }
        Ok(task) if is_copy_name(name, &task.id, ".json") => return Content::TaskCopy(task),
        Ok(_) => String::from("its id is not its file's name"),
        Err(e) => e.to_string(),
    };
    match list_from_json(text) {
        Ok(list) if list.id != folder => Content::Unreadable(String::from("its id is not its folder's")),
        Ok(list) if name == crate::task::LIST_FILE => Content::List(list),
        Ok(list) if is_copy_name(name, "list", ".json") => Content::ListCopy(list),
        _ => Content::Unreadable(why),
    }
}

/// Whether the file `key` of the store reads.
#[must_use]
pub fn is_readable(key: &str, bytes: &[u8]) -> bool {
    !matches!(content(key, bytes, NaiveDateTime::default()), Content::Unreadable(_))
}

/// A scan of the store with its files read.
#[derive(Debug, Clone, Default)]
pub struct TaskScan {
    scan: Scan,
    contents: HashMap<String, Content>,
    /// The files that could not be read, with why.
    pub skipped: Vec<Skipped>,
}

/// Reads what changed in the store since `seen` ([`TaskFiles::stamps`]; empty: everything). Blocks.
///
/// # Errors
///
/// As [`scan`].
pub fn read(drive: &dyn Drive, seen: &HashMap<String, Stamp>, now: NaiveDateTime) -> Result<TaskScan, String> {
    scan(drive, &[PREFIX], reads, seen).map(|scan| read_scan(scan, now))
}

/// A scan of [`PREFIX`] with its files read.
#[must_use]
pub fn read_scan(scan: Scan, now: NaiveDateTime) -> TaskScan {
    let mut out = TaskScan::default();
    for Found { key, bytes, .. } in &scan.files {
        let content = content(key, bytes, now);
        if let Content::Unreadable(reason) = &content {
            out.skipped.push(Skipped {
                key: key.clone(),
                reason: reason.clone(),
            });
        }
        out.contents.insert(key.clone(), content);
    }
    for (key, reason) in &scan.errors {
        out.skipped.push(Skipped {
            key: key.clone(),
            reason: reason.clone(),
        });
    }
    out.scan = scan;
    out
}

/// The app's lists, tasks and settings, and the queue its writes go through.
pub struct Book<'a> {
    pub lists: &'a mut Vec<TaskList>,
    pub tasks: &'a mut Vec<Task>,
    pub settings: &'a mut Settings,
    pub queue: &'a mut WriteQueue,
    /// The task the user types into now: its words stay on the screen.
    pub typing: Option<&'a str>,
}

/// What changed in the app's lists and tasks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct News {
    /// Something did: the window is built again.
    pub changed: bool,
    /// The tasks that were added (new, or deleted here and edited elsewhere).
    pub arrived: Vec<String>,
    /// The tasks deleted elsewhere.
    pub gone: Vec<String>,
    /// The tasks with a field both sides changed: the other value is in [`Task::kept`].
    pub conflicts: Vec<String>,
    /// Attachments that are not in the folder of their task's list: `(from, to)`, for the app to move.
    pub moves: Vec<(String, String)>,
}

/// The files of the task store as this device last read or wrote them.
#[derive(Debug, Clone, Default)]
pub struct TaskFiles {
    known: Known,
    /// The lists that were deleted, for a task that turns up in one of them.
    old_lists: Vec<TaskList>,
    /// The attachments a task has listed: one that was removed does not come back as a copy.
    listed: BTreeSet<String>,
}

/// Whether two tasks are one in their files.
fn same(x: &Task, y: &Task) -> bool {
    x == y || task_to_json(x) == task_to_json(y)
}

/// The id a task's or a copy's key names.
fn id_in(key: &str) -> Option<String> {
    match parse_key(key) {
        KeyKind::Task { task, .. } => Some(task),
        _ => None,
    }
}

impl TaskFiles {
    #[must_use]
    pub fn new() -> TaskFiles {
        TaskFiles::default()
    }

    /// What [`read`] compares with.
    #[must_use]
    pub fn stamps(&self) -> HashMap<String, Stamp> {
        self.known.stamps()
    }

    /// Another scan is wanted soon: a file was not there, which may be a sync tool replacing it.
    #[must_use]
    pub fn look_again(&self) -> bool {
        self.known.look_again()
    }

    /// The writes of `batch`, just taken from `queue`, with what each replaces, for [`crate::shared_files::save`] and
    /// [`crate::task_merge::merge_file`].
    #[must_use]
    pub fn checked(&self, batch: Vec<Write>, queue: &WriteQueue) -> Vec<Checked> {
        self.known.checked(batch, queue, reads)
    }

    /// Queues the file of `t`, which moved from the list `from`: the old file goes once the new one is
    /// written, so a failure between the two leaves one file too many and not none.
    pub fn moved(&mut self, queue: &mut WriteQueue, t: &Task, from: &str) {
        let old = task_key(from, &t.id);
        queue.put(t.key(), task_to_json(t).into_bytes());
        if old != t.key() {
            queue.delete(old.clone());
            self.known.delete_after(old, t.key());
        }
    }

    /// Queues the file of `list` when another device deleted it and a task of it is saved here.
    pub fn keep_list(&self, queue: &mut WriteQueue, lists: &[TaskList], list: &str) {
        let key = list_key(list);
        if self.known.bytes(&key).is_none() && self.known.former(&key).is_some() && queue.waiting(&key).is_none() {
            if let Some(l) = lists.iter().find(|l| l.id == list) {
                queue.put(key, list_to_json(l).into_bytes());
            }
        }
    }

    /// Remembers a list that was deleted here.
    pub fn deleted_list(&mut self, list: TaskList) {
        self.old_lists.retain(|l| l.id != list.id);
        self.old_lists.push(list);
    }

    /// The files of the store below the folder of `list` that this device knows: what goes with a
    /// deleted list. A task another device put there meanwhile is not among them.
    #[must_use]
    pub fn keys_of_list(&self, list: &str) -> Vec<String> {
        let folder = format!("{TASKS_DIR}/{list}/");
        self.known.keys().filter(|k| k.starts_with(&folder)).map(str::to_string).collect()
    }

    /// Takes in what a batch did: what was merged in on the way is shown, a task that was kept from its
    /// delete is there again.
    pub fn take_saved(&mut self, book: &mut Book<'_>, saved: &Saved, now: NaiveDateTime) -> News {
        let changes = self.known.landed(saved);
        let contents = changes
            .iter()
            .filter_map(|c| Some((c.key.clone(), content(&c.key, c.now.as_deref()?, now))))
            .collect();
        self.apply(book, changes, contents, now)
    }

    /// Takes in changes of `known`, the app's own record of the store's files, which it got from
    /// [`Known::take`] (with [`is_readable`]) or [`Known::landed`]. For an app that shows the tasks beside
    /// its own files (a To-Do bar).
    pub fn take_changes(&mut self, known: &mut Known, book: &mut Book<'_>, changes: Vec<Change>, now: NaiveDateTime) -> News {
        std::mem::swap(&mut self.known, known);
        let contents = changes
            .iter()
            .filter_map(|c| Some((c.key.clone(), content(&c.key, c.now.as_deref()?, now))))
            .collect();
        let news = self.apply(book, changes, contents, now);
        std::mem::swap(&mut self.known, known);
        news
    }

    /// Takes in a scan.
    pub fn take_scan(&mut self, book: &mut Book<'_>, scan: TaskScan, now: NaiveDateTime) -> News {
        let TaskScan { scan, contents, .. } = scan;
        let others = scan.others.clone();
        let changes = self
            .known
            .take(scan, |f| !matches!(contents.get(&f.key), None | Some(Content::Unreadable(_))));
        let mut news = self.apply(book, changes, contents, now);
        self.adopt_attachments(book, &others, &mut news);
        news
    }

    fn apply(
        &mut self,
        book: &mut Book<'_>,
        changes: Vec<Change>,
        mut contents: HashMap<String, Content>,
        now: NaiveDateTime,
    ) -> News {
        let mut news = News::default();
        if changes.is_empty() {
            return news;
        }
        let mut at = Places::of(self, book);
        let mut gone = Vec::new();
        let mut copies = Vec::new();
        for change in changes {
            let Change { key, base, now: there } = change;
            if there.is_none() {
                gone.push((key, base));
                continue;
            }
            match contents.remove(&key) {
                Some(Content::Settings(theirs)) => {
                    let base = base.and_then(|b| settings_from_json(std::str::from_utf8(&b).ok()?).ok());
                    let merged = merge_settings(base.as_ref(), book.settings, &theirs);
                    if merged == theirs {
                        book.queue.forget(&key);
                    } else {
                        book.queue.put(key, settings_to_json(&merged).into_bytes());
                    }
                    news.changed |= *book.settings != merged;
                    *book.settings = merged;
                }
                Some(Content::List(theirs)) => self.take_list(book, &mut news, &key, base.as_deref(), theirs),
                Some(Content::Task(theirs)) => {
                    let base = base
                        .map(|b| (b, theirs.list.clone()))
                        .or_else(|| self.made_from(&at, &theirs.id, &key))
                        .and_then(|(b, list)| read_task(&b, &list, now).ok());
                    self.take_task(book, &mut news, &mut at, &key, base.as_ref(), theirs, false);
                }
                Some(Content::OldTask(theirs)) => {
                    let id = theirs.id.clone();
                    self.take_task(book, &mut news, &mut at, &key, None, theirs, false);
                    if let Some(&i) = at.tasks.get(&id) {
                        book.queue.put(book.tasks[i].key(), task_to_json(&book.tasks[i]).into_bytes());
                    }
                }
                Some(copy @ (Content::ListCopy(_) | Content::TaskCopy(_))) => copies.push((key, copy)),
                Some(Content::Unreadable(_)) | None => {}
            }
        }
        // After the files they are copies of.
        for (key, copy) in copies {
            match copy {
                Content::ListCopy(theirs) => {
                    if let Some(l) = book.lists.iter_mut().find(|l| l.id == theirs.id) {
                        let merged = merge_lists(None, l, &theirs);
                        if merged != *l {
                            *l = merged;
                            news.changed = true;
                            book.queue.put(l.key(), list_to_json(l).into_bytes());
                        }
                    } else {
                        book.queue.put(theirs.key(), list_to_json(&theirs).into_bytes());
                        book.lists.push(theirs.clone());
                        news.changed = true;
                    }
                    self.drop_after(book.queue, key, list_key(&theirs.id));
                }
                Content::TaskCopy(theirs) => {
                    self.take_task(book, &mut news, &mut at, &key, None, theirs, true);
                }
                _ => {}
            }
        }
        for (key, base) in gone {
            self.take_gone(book, &mut news, &key, base.as_deref(), now);
        }
        self.tidy_lists(book, &mut news);
        news
    }

    /// The version a task that turned up as the file `key` was made from, and its list: the file it had
    /// before it was moved elsewhere. Not known when its other file is still there, which may be a newer
    /// version.
    fn made_from(&self, at: &Places, id: &str, key: &str) -> Option<(Vec<u8>, String)> {
        let moved = at
            .files
            .get(id)
            .and_then(|files| files.iter().find(|old| *old != key && self.known.is_missing(old)))
            .and_then(|old| Some((self.known.bytes(old)?, old)));
        let (bytes, old) = moved.or_else(|| {
            let old = at.former.get(id).filter(|old| *old != key)?;
            Some((self.known.former(old)?, old))
        })?;
        match parse_key(old) {
            KeyKind::Task { list, .. } => Some((bytes.to_vec(), list)),
            _ => None,
        }
    }

    /// Queues the delete of `key` after the write of `first`, when that is waiting.
    fn drop_after(&mut self, queue: &mut WriteQueue, key: String, first: String) {
        if queue.waiting(&first).is_some() {
            self.known.delete_after(key.clone(), first);
        }
        queue.delete(key);
    }

    fn take_list(&mut self, book: &mut Book<'_>, news: &mut News, key: &str, base: Option<&[u8]>, theirs: TaskList) {
        let Some(i) = book.lists.iter().position(|l| l.id == theirs.id) else {
            book.queue.forget(key);
            book.lists.push(theirs);
            news.changed = true;
            return;
        };
        let base = base.and_then(|b| list_from_json(std::str::from_utf8(b).ok()?).ok());
        let merged = if base.is_none() && book.queue.waiting(key).is_none() {
            // The list was only made up for a task whose list file had not arrived.
            theirs.clone()
        } else {
            merge_lists(base.as_ref(), &book.lists[i], &theirs)
        };
        if merged == theirs {
            book.queue.forget(key);
        } else {
            book.queue.put(key.to_string(), list_to_json(&merged).into_bytes());
        }
        news.changed |= book.lists[i] != merged;
        book.lists[i] = merged;
    }

    /// Takes in the version `theirs` of a task, read from `key` (`copy`: a sync tool's copy, which goes).
    #[allow(clippy::too_many_arguments)] // one step of `apply`, on its state
    fn take_task(
        &mut self,
        book: &mut Book<'_>,
        news: &mut News,
        at: &mut Places,
        key: &str,
        base: Option<&Task>,
        theirs: Task,
        copy: bool,
    ) {
        let id = theirs.id.clone();
        let i = match at.tasks.get(&id) {
            Some(&i) => {
                let typing = book.typing == Some(id.as_str());
                let (merged, _) = merge_tasks(base, &book.tasks[i], &theirs, typing);
                // Kept here now, or by the save that found the other version.
                if merged.kept.len() > book.tasks[i].kept.len() && !news.conflicts.contains(&id) {
                    news.conflicts.push(id.clone());
                }
                news.changed |= merged != book.tasks[i];
                book.tasks[i] = merged;
                i
            }
            None => {
                // New here, or deleted here while it was edited there: the edit stays.
                book.tasks.push(theirs.clone());
                let i = book.tasks.len() - 1;
                at.tasks.insert(id.clone(), i);
                news.arrived.push(id.clone());
                news.changed = true;
                i
            }
        };
        let target = book.tasks[i].key();
        let as_there = !copy && target == key && same(&book.tasks[i], &theirs);
        let as_known = copy && self.known.bytes(&target).is_some_and(|b| b == task_to_json(&book.tasks[i]).as_bytes());
        if as_there || as_known {
            book.queue.forget(&target);
        } else {
            book.queue.put(target.clone(), task_to_json(&book.tasks[i]).into_bytes());
        }
        // Its other files: the copy, or the one in the list it was moved from.
        for other in at.files.get(&id).cloned().unwrap_or_default() {
            if other != target {
                self.drop_after(book.queue, other, target.clone());
            }
        }
        if key != target {
            self.drop_after(book.queue, key.to_string(), target.clone());
        }
    }

    fn take_gone(&mut self, book: &mut Book<'_>, news: &mut News, key: &str, base: Option<&[u8]>, now: NaiveDateTime) {
        let KeyKind::Task { list, task: id } = parse_key(key) else {
            return;
        };
        let Some(i) = book.tasks.iter().position(|t| t.id == id && t.list == list) else {
            // Deleted or moved here too.
            book.queue.forget(key);
            return;
        };
        let unchanged = book.typing != Some(id.as_str())
            && base
            .and_then(|b| read_task(b, &list, now).ok())
            .is_some_and(|b| same(&b, &book.tasks[i]));
        if unchanged {
            book.queue.forget(key);
            book.tasks.remove(i);
            news.gone.push(id);
            news.changed = true;
        } else {
            // Edited here (or being typed into now), deleted there: the edit stays.
            book.queue.put(key.to_string(), task_to_json(&book.tasks[i]).into_bytes());
        }
    }

    /// Every task has its list, and a list whose file another device deleted goes with its last task.
    fn tidy_lists(&mut self, book: &mut Book<'_>, news: &mut News) {
        let used: BTreeSet<String> = book.tasks.iter().map(|t| t.list.clone()).collect();
        let mut i = 0;
        while i < book.lists.len() {
            let key = book.lists[i].key();
            let deleted = self.known.bytes(&key).is_none()
                && self.known.former(&key).is_some()
                && !matches!(book.queue.waiting(&key), Some(Write::Put { .. }));
            if deleted && !used.contains(&book.lists[i].id) {
                let list = book.lists.remove(i);
                self.deleted_list(list);
                news.changed = true;
            } else {
                i += 1;
            }
        }
        for id in used {
            if book.lists.iter().any(|l| l.id == id) {
                continue;
            }
            news.changed = true;
            if let Some(at) = self.old_lists.iter().position(|l| l.id == id) {
                // Deleted here while a task was added to it elsewhere.
                let list = self.old_lists.remove(at);
                book.queue.put(list.key(), list_to_json(&list).into_bytes());
                book.lists.push(list);
            } else {
                let order = book.lists.iter().map(|l| l.order).max().unwrap_or(0) + 1;
                let name = unnamed_list_name(&id).to_string();
                book.lists.push(TaskList::new(id, name, order));
            }
        }
    }

    /// Two devices attached files of one name, and the sync tool kept one of them under a name of its
    /// own: the task lists it too. Files left in the folder of another list are named for a move.
    fn adopt_attachments(&mut self, book: &mut Book<'_>, others: &[(String, u64)], news: &mut News) {
        let mut places: Option<HashMap<String, usize>> = None;
        for (key, size) in others {
            let KeyKind::Attachment { list, task, name } = parse_key(key) else {
                continue;
            };
            if self.listed.contains(key) {
                continue;
            }
            let places = places.get_or_insert_with(|| {
                book.tasks.iter().enumerate().map(|(i, t)| (t.id.clone(), i)).collect()
            });
            let Some(&i) = places.get(&task) else {
                continue;
            };
            let t = &mut book.tasks[i];
            let is_listed = t.attachments.iter().any(|a| a.name == name);
            if is_listed && t.list != list {
                // The task was moved on both devices, or the files were added while it moved.
                let step = (attachments_prefix(&list, &task), attachments_prefix(&t.list, &task));
                if !news.moves.contains(&step) {
                    news.moves.push(step);
                }
                continue;
            }
            let is_copy = !is_listed
                && t.list == list
                && name.to_lowercase().contains("conflict")
                && book.queue.waiting(key).is_none()
                && t.attachments.iter().any(|a| {
                    let (stem, suffix) = a.name.rfind('.').map_or((a.name.as_str(), ""), |dot| a.name.split_at(dot));
                    is_copy_name(&name, stem, suffix)
                });
            if is_copy {
                t.attachments.push(Attachment { name, size: *size });
                let json = task_to_json(t).into_bytes();
                book.queue.put(task_key(&list, &task), json);
                news.changed = true;
            }
            if is_listed || is_copy {
                self.listed.insert(key.clone());
            }
        }
    }
}

/// Where the tasks and their files are, by id.
struct Places {
    tasks: HashMap<String, usize>,
    files: HashMap<String, Vec<String>>,
    /// The file each had before it was deleted elsewhere.
    former: HashMap<String, String>,
}

impl Places {
    fn of(files: &TaskFiles, book: &Book<'_>) -> Places {
        let mut by_id: HashMap<String, Vec<String>> = HashMap::new();
        for key in files.known.keys() {
            if let Some(id) = id_in(key) {
                by_id.entry(id).or_default().push(key.to_string());
            }
        }
        Places {
            tasks: book.tasks.iter().enumerate().map(|(i, t)| (t.id.clone(), i)).collect(),
            files: by_id,
            former: files
                .known
                .former_keys()
                .filter_map(|key| Some((id_in(key)?, key.to_string())))
                .collect(),
        }
    }
}

#[cfg(test)]
#[path = "task_sync_test.rs"]
mod task_sync_test;
