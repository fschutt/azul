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

use std::collections::{BTreeSet, HashMap, HashSet};

use azul_storage::{Drive, DriveError};
use chrono::{DateTime, Local, NaiveDateTime, Utc};

use crate::{
    shared_files::{is_copy_name, scan, Against, Change, Checked, Found, Kind, Known, Saved, Scan, Stamp},
    task::{
        attachment_key, attachments_prefix, list_from_json, list_key, list_to_json, parse_key, settings_from_json, settings_to_json,
        task_from_json, task_key, task_to_json, unnamed_list_name, Attachment, FileError, KeyKind, Settings,
        Task, TaskList, CALENDAR_TASK_FORMAT, SETTINGS_KEY, TASKS_DIR,
    },
    task_merge::{merge_lists, merge_settings, merge_tasks, read_task},
    task_store::Skipped,
    write_queue::{Write, WriteQueue},
};

/// The prefix of the store's keys.
pub const PREFIX: &str = "tasks/";
/// Where the attachments of deleted tasks go for a while: another device may have edited the task, which
/// then stays, with its files (`tasks/.trash/<list>/<task>/<name>`).
pub const TRASH: &str = "tasks/.trash/";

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

/// What the clock on this device's wall shows at `now`: when a task of the old format was made, whose file does not say it.
fn on_the_wall(now: DateTime<Utc>) -> NaiveDateTime {
    now.with_timezone(&Local).naive_local()
}

/// What the file `key` holds. `now` dates a task of the old format.
fn content(key: &str, bytes: &[u8], now: DateTime<Utc>) -> Content {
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
    let why = match read_task(bytes, folder, on_the_wall(now)) {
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

/// What the file `key` of the store is to an app that shows its tasks.
#[must_use]
pub fn kind(key: &str, bytes: &[u8]) -> Kind {
    kind_of(&content(key, bytes, DateTime::default()))
}

fn kind_of(content: &Content) -> Kind {
    match content {
        Content::Unreadable(_) => Kind::Unreadable,
        Content::ListCopy(l) => Kind::CopyOf(l.key()),
        Content::TaskCopy(t) => Kind::CopyOf(t.key()),
        Content::Settings(_) | Content::List(_) | Content::Task(_) | Content::OldTask(_) => Kind::File,
    }
}

/// A scan of the store with its files read.
#[derive(Debug, Clone, Default)]
pub struct TaskScan {
    scan: Scan,
    contents: HashMap<String, Content>,
    /// The files that could not be read, with why.
    pub skipped: Vec<Skipped>,
}

impl TaskScan {
    /// Whether a file of the task that `key`, a file in the trash, belonged to was read.
    #[must_use]
    pub fn wants_back(&self, key: &str) -> bool {
        let Some((task, _)) = thrown_away(key) else {
            return false;
        };
        self.contents.keys().any(|k| id_in(k).is_some_and(|id| id == task))
    }
}

/// Reads what changed in the store since `seen` ([`TaskFiles::stamps`]; empty: everything). Blocks.
///
/// # Errors
///
/// As [`scan`].
pub fn read(drive: &dyn Drive, seen: &HashMap<String, Stamp>, now: DateTime<Utc>) -> Result<TaskScan, String> {
    scan(drive, &[PREFIX], reads, seen).map(|scan| read_scan(scan, now))
}

/// A scan of [`PREFIX`] with its files read.
#[must_use]
pub fn read_scan(scan: Scan, now: DateTime<Utc>) -> TaskScan {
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
    /// The tasks with a field both sides changed: the other value is in [`Task::kept`]. Also those made of two versions
    /// on a device that does not have the one both came from: what one side took away may be back.
    pub conflicts: Vec<String>,
    /// The lists (their names now) with a name or group both sides changed: the other is in
    /// [`TaskList::kept`]. Also those made of two versions as in [`News::conflicts`].
    pub lists: Vec<String>,
    /// The settings were made of two versions in the same way.
    pub settings: bool,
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

/// Where the task of `key` is now: there, or in the list another device moved it to. For an app that
/// writes one task without reading all of them. A drive that does not answer says `key`: the save tells.
#[must_use]
pub fn key_now(drive: &dyn Drive, key: &str) -> String {
    let Some(id) = id_in(key) else {
        return key.to_string();
    };
    if !matches!(drive.head(key), Err(DriveError::NotFound { .. })) {
        return key.to_string();
    }
    azul_storage::ops::list_all(drive, PREFIX)
        .unwrap_or_default()
        .into_iter()
        .map(|o| o.key)
        .find(|k| matches!(parse_key(k), KeyKind::Task { task, .. } if task == id))
        .unwrap_or_else(|| key.to_string())
}

/// The task of a past version of a file: in the list it says it is in (`list` when it does not say).
fn read_task_where_it_says(bytes: &[u8], list: &str, now: DateTime<Utc>) -> Option<Task> {
    let text = std::str::from_utf8(bytes).ok()?;
    task_from_json(text).ok().or_else(|| read_task(bytes, list, on_the_wall(now)).ok())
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

    /// As [`Known::in_window`].
    #[cfg(test)]
    #[must_use]
    pub fn in_window(number: u64) -> TaskFiles {
        TaskFiles { known: Known::in_window(number), ..TaskFiles::default() }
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
        self.known.delete_at_once(&t.key());
        queue.put(t.key(), task_to_json(t).into_bytes());
        if old != t.key() {
            self.known.pass_on(&old, &t.key());
            queue.delete(old.clone());
            self.known.delete_for(old, t.key());
        }
    }

    /// Queues the delete of the tasks with the files `keys`: of every file each of them has, and of a sync tool's copies that
    /// hold no more than they do. The names of the store are gone through once, however many tasks go.
    pub fn delete(&mut self, queue: &mut WriteQueue, keys: &[String]) {
        let ids: HashSet<String> = keys.iter().filter_map(|key| id_in(key)).collect();
        let mut files_of: HashMap<String, Vec<String>> = HashMap::new();
        for file in self.known.keys() {
            if let Some(id) = id_in(file).filter(|id| ids.contains(id)) {
                files_of.entry(id).or_default().push(file.to_string());
            }
        }
        for key in keys {
            let mut files = id_in(key).and_then(|id| files_of.remove(&id)).unwrap_or_default();
            files.retain(|file| file != key);
            files.push(key.clone());
            for file in files {
                for copy in self.known.held_copies(&file) {
                    self.known.delete_at_once(&copy);
                    queue.delete(copy);
                }
                self.known.delete_at_once(&file);
                queue.delete(file);
            }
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
    pub fn take_saved(&mut self, book: &mut Book<'_>, saved: &Saved, now: DateTime<Utc>) -> News {
        let changes = self.known.landed(saved, kind);
        let contents = changes
            .iter()
            .filter_map(|c| Some((c.key.clone(), content(&c.key, c.now.as_deref()?, now))))
            .collect();
        self.apply(book, changes, contents, now)
    }

    /// Takes in changes of `known`, the app's own record of the store's files, which it got from
    /// [`Known::take`] or [`Known::landed`] with [`kind`]. For an app that shows the tasks beside
    /// its own files (a To-Do bar).
    pub fn take_changes(&mut self, known: &mut Known, book: &mut Book<'_>, changes: Vec<Change>, now: DateTime<Utc>) -> News {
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
    pub fn take_scan(&mut self, book: &mut Book<'_>, scan: TaskScan, now: DateTime<Utc>) -> News {
        let TaskScan { scan, contents, .. } = scan;
        let others = scan.others.clone();
        let changes = self
            .known
            .take(scan, |key, _| contents.get(key).map_or(Kind::Unreadable, kind_of));
        let mut news = self.apply(book, changes, contents, now);
        self.adopt_attachments(book, &others, &mut news);
        news
    }

    fn apply(
        &mut self,
        book: &mut Book<'_>,
        changes: Vec<Change>,
        mut contents: HashMap<String, Content>,
        now: DateTime<Utc>,
    ) -> News {
        let mut news = News::default();
        if changes.is_empty() {
            self.take_lone_copies(book, &mut news, now);
            self.tidy_copies(book);
            return news;
        }
        let mut at = Places::of(self, book);
        // The files, then the copies of them, then what is gone: `Known` hands them out in this order.
        for change in &changes {
            if change.now.is_none() {
                self.take_gone(book, &mut news, &at, &change.key, change.base.as_deref(), now);
                continue;
            }
            let (key, base) = (&change.key, change.base.as_deref());
            match contents.remove(key) {
                Some(Content::Settings(theirs)) => {
                    let base = base.and_then(|b| settings_from_json(std::str::from_utf8(b).ok()?).ok());
                    let merged = if change.old {
                        book.settings.clone()
                    } else {
                        merge_settings(base.as_ref(), book.settings, &theirs)
                    };
                    if merged == theirs && self.known.says_all(key) {
                        book.queue.forget(key);
                    } else {
                        book.queue.put(key.clone(), settings_to_json(&merged).into_bytes());
                    }
                    if change.is_told(*book.settings != theirs) {
                        news.settings = true;
                        news.changed = true;
                    }
                    news.changed |= *book.settings != merged;
                    *book.settings = merged;
                }
                Some(Content::List(theirs) | Content::ListCopy(theirs)) => {
                    self.take_list(book, &mut news, change, theirs);
                }
                Some(Content::Task(theirs) | Content::TaskCopy(theirs)) => {
                    self.take_task(book, &mut news, &mut at, change, theirs, now);
                }
                Some(Content::OldTask(theirs)) => {
                    let id = theirs.id.clone();
                    self.take_task(book, &mut news, &mut at, change, theirs, now);
                    if let Some(&i) = at.tasks.get(&id) {
                        book.queue.put(book.tasks[i].key(), task_to_json(&book.tasks[i]).into_bytes());
                    }
                }
                Some(Content::Unreadable(_)) | None => {}
            }
        }
        self.take_lone_copies(book, &mut news, now);
        self.tidy_lists(book, &mut news);
        self.tidy_copies(book);
        news
    }

    /// The copies of a file whose task has another file now, in the list it was moved to: what that one does not
    /// hold is merged into it.
    fn take_lone_copies(&mut self, book: &mut Book<'_>, news: &mut News, now: DateTime<Utc>) {
        let lone = self.known.lone_copies();
        if lone.is_empty() {
            return;
        }
        let mut at = Places::of(self, book);
        for (copy, main) in lone {
            let Some(i) = id_in(&main).and_then(|id| at.tasks.get(&id).copied()) else {
                continue;
            };
            let key = book.tasks[i].key();
            let Some(bytes) = self.known.bytes(&copy).map(<[u8]>::to_vec).filter(|_| self.is_there(&key)) else {
                continue;
            };
            let Content::TaskCopy(mut theirs) = content(&copy, &bytes, now) else {
                continue;
            };
            let files = at.files.get(&book.tasks[i].id).cloned().unwrap_or_default();
            let against = self.known.against_record(&bytes, &copy, &key, &files, true);
            self.known.follow(&copy, &key);
            if against.base().is_none() {
                // The folder is only where the tool put it.
                theirs.list.clone_from(&book.tasks[i].list);
            }
            let change = Change::of(&copy, &bytes, against, Some(key));
            self.take_task(book, news, &mut at, &change, theirs, now);
        }
    }

    /// A sync tool's copy goes once the file it is a copy of says that it holds it, on the drive.
    fn tidy_copies(&mut self, book: &mut Book<'_>) {
        for key in self.known.silent(reads) {
            let text = match parse_key(&key) {
                KeyKind::Task { list, task } => {
                    book.tasks.iter().find(|t| t.id == task && t.list == list).map(task_to_json)
                }
                KeyKind::List { list } => book.lists.iter().find(|l| l.id == list).map(list_to_json),
                KeyKind::Settings => Some(settings_to_json(book.settings)),
                KeyKind::Attachment { .. } | KeyKind::Other => None,
            };
            if let Some(text) = text {
                book.queue.put(key, text.into_bytes());
            }
        }
        for copy in self.known.finished_copies() {
            // Only copies of this store's files: the app may keep others in the same books.
            if reads(&copy) && book.queue.waiting(&copy).is_none() {
                self.known.delete_copy(&copy);
                book.queue.delete(copy);
            }
        }
    }

    /// Queues the delete of `key`, whose task is in the file `stays` now.
    fn drop_for(&mut self, queue: &mut WriteQueue, key: String, stays: String) {
        self.known.delete_for(key.clone(), stays);
        queue.delete(key);
    }

    fn take_list(&mut self, book: &mut Book<'_>, news: &mut News, change: &Change, theirs: TaskList) {
        let key = theirs.key();
        let now = change.now.as_deref().unwrap_or_default();
        let is_copy = change.copy_of.is_some();
        let Some(i) = book.lists.iter().position(|l| l.id == theirs.id) else {
            if is_copy {
                self.known.merged_in(&key, now);
                book.queue.put(key, list_to_json(&theirs).into_bytes());
            } else {
                book.queue.forget(&key);
            }
            book.lists.push(theirs);
            news.changed = true;
            return;
        };
        if change.old {
            if !is_copy {
                book.queue.put(key, list_to_json(&book.lists[i]).into_bytes());
            }
            return;
        }
        let base = change.base.as_ref().and_then(|b| list_from_json(std::str::from_utf8(b).ok()?).ok());
        let made_up = !is_copy && base.is_none() && self.known.is_new(&key) && book.queue.waiting(&key).is_none();
        let merged = if made_up {
            // The list was only made up for a task whose list file had not arrived.
            theirs.clone()
        } else {
            merge_lists(base.as_ref(), &book.lists[i], &theirs)
        };
        let told = |l: &TaskList| (l.name.clone(), l.group.clone(), l.color);
        let differ = told(&book.lists[i]) != told(&theirs);
        if merged.kept.len() > book.lists[i].kept.len() || !made_up && change.is_told(differ) {
            news.lists.push(merged.name.clone());
            news.changed = true;
        }
        self.known.shows(&key, list_to_json(&merged).as_bytes());
        if is_copy {
            // Written in any case: the file says then that the copy is in it.
            self.known.merged_in(&key, now);
            book.queue.put(key, list_to_json(&merged).into_bytes());
        } else if merged == theirs && self.known.says_all(&key) {
            book.queue.forget(&key);
        } else {
            book.queue.put(key, list_to_json(&merged).into_bytes());
        }
        news.changed |= book.lists[i] != merged;
        book.lists[i] = merged;
    }

    /// Takes in a version of a task: its file, the file of another list it turned up in, or a sync tool's
    /// copy.
    fn take_task(
        &mut self,
        book: &mut Book<'_>,
        news: &mut News,
        at: &mut Places,
        change: &Change,
        theirs: Task,
        now: DateTime<Utc>,
    ) {
        let id = theirs.id.clone();
        let is_copy = change.copy_of.is_some();
        let Some(&i) = at.tasks.get(&id) else {
            // New here, or deleted here while it was edited there: the edit stays.
            at.tasks.insert(id.clone(), book.tasks.len());
            // What was merged into the one that went is not in this one.
            self.known.starts_anew(&theirs.key());
            // `at` is as old as this look. No file has come since, and one that went has nothing left to start anew.
            for file in [&at.files, &at.former, &at.deleted].into_iter().filter_map(|names| names.get(&id)).flatten() {
                self.known.starts_anew(file);
            }
            self.known.taken(&change.key);
            news.arrived.push(id);
            news.changed = true;
            let target = theirs.key();
            if is_copy {
                self.known.merged_in(&target, change.now.as_deref().unwrap_or_default());
                book.queue.put(target, task_to_json(&theirs).into_bytes());
            } else {
                book.queue.forget(&change.key);
            }
            book.tasks.push(theirs);
            return;
        };
        let their_bytes = change.now.as_deref().unwrap_or_default();
        let shown = book.tasks[i].key();
        let files = at.files.get(&id).cloned().unwrap_or_default();
        if let Some(main) = change.copy_of.as_ref().filter(|main| self.known.bytes(main).is_none()) {
            // A copy of the file the task had before it was moved.
            let here = std::iter::once(&shown).chain(&files).find(|k| *k != main && self.known.bytes(k).is_some());
            if let Some(here) = here {
                self.known.follow(&change.key, here);
            }
        }
        // What it is merged against: what is shown was made from every file the task has here.
        let against = if change.saved {
            change.against()
        } else if is_copy || self.known.has_file(&shown, &files) {
            self.known.against_record(their_bytes, &change.key, &shown, &files, is_copy)
        } else if let Some(former) = at.former.get(&id).and_then(|keys| self.known.former_of(keys)).map(<[u8]>::to_vec) {
            // Every file of it was deleted elsewhere: what is shown was made from the last one.
            self.known.merged_in(&shown, &former);
            self.known.against(their_bytes, &shown, &former)
        } else {
            change.against()
        };
        let window = self.known.window_of(&shown, &files);
        self.known.taken(&change.key);
        let before = book.tasks[i].clone();
        let merged = match &against {
            Against::Nothing => before.clone(),
            Against::Base(_) | Against::Unsure(_) => {
                let typing = book.typing == Some(id.as_str());
                let base = against.base().and_then(|b| read_task_where_it_says(b, &theirs.list, now));
                merge_tasks(base.as_ref(), &before, &theirs, typing, now).0
            }
        };
        // Kept here now, or by the save that found the other version. When this device does not have the version
        // both were made from, what one side took away is back, or stays although the other side took it away:
        // that is said too.
        let unsure = change.is_told(false) || against.is_unsure() && !same(&before, &theirs);
        if (unsure || merged.kept.len() > before.kept.len()) && !news.conflicts.contains(&id) {
            news.conflicts.push(id.clone());
            // Also when what is shown stays: the window has a word to say.
            news.changed = true;
        }
        news.changed |= merged != before;
        let target = merged.key();
        let as_there = !is_copy && target == change.key && same(&merged, &theirs);
        if before.key() != target && matches!(book.queue.waiting(&before.key()), Some(Write::Put { .. })) {
            // The merge sent it to another list than the user did a moment ago: that file is not made.
            book.queue.forget(&before.key());
        }
        book.tasks[i] = merged;
        if is_copy && against != Against::Nothing || target != change.key && !is_copy {
            // The next write of its file says that this version is in it.
            self.known.merged_in(&target, their_bytes);
        }
        let json = |t: &Task| task_to_json(t).into_bytes();
        let shown_now = json(&book.tasks[i]);
        self.known.shows(&target, &shown_now);
        if let Some((bytes, line)) = window {
            let was = read_task_where_it_says(&bytes, &before.list, now);
            if !was.is_some_and(|was| same(&was, &before)) {
                self.known.name_edits(&target, &line, &json(&before), &shown_now);
            }
        }
        self.known.pass_on(&before.key(), &target);
        if let Some(main) = &change.copy_of {
            self.known.pass_on(main, &target);
        }
        if is_copy && against == Against::Nothing {
            return;
        }
        // Its other files: the one in the list it was moved from (by the user, by the version that came, or by a
        // copy), or this one. They go only when the file that stays says that it was made from them: another
        // device may choose the other list, and two deletes would leave none.
        let mut others = at.files.get(&id).cloned().unwrap_or_default();
        if !is_copy {
            others.push(change.key.clone());
        }
        // The ones that are still to be merged come later.
        others.retain(|other| *other != target && !self.known.is_open(other));
        others.sort();
        others.dedup();
        for other in &others {
            self.known.pass_on(other, &target);
        }
        self.known.delete_at_once(&target);
        let mut open = !as_there;
        for other in &others {
            if !self.known.is_made_from(&target, other) {
                if let Some(bytes) = self.known.bytes(other).map(<[u8]>::to_vec) {
                    self.known.merged_in(&target, &bytes);
                    open = true;
                }
            }
        }
        if open || !self.known.says_all(&target) {
            book.queue.put(target.clone(), task_to_json(&book.tasks[i]).into_bytes());
        } else {
            book.queue.forget(&target);
        }
        for other in others {
            self.drop_for(book.queue, other, target.clone());
        }
    }

    fn take_gone(
        &mut self,
        book: &mut Book<'_>,
        news: &mut News,
        at: &Places,
        key: &str,
        base: Option<&[u8]>,
        now: DateTime<Utc>,
    ) {
        let KeyKind::Task { list, task: id } = parse_key(key) else {
            return;
        };
        let Some(i) = book.tasks.iter().position(|t| t.id == id && t.list == list) else {
            // Deleted or moved here too.
            book.queue.forget(key);
            return;
        };
        // Two devices moved it: it is in the other list.
        let other = at.files.get(&id).into_iter().flatten().find(|k| *k != key && self.is_there(k)).cloned();
        if let Some((other, bytes)) = other.and_then(|k| Some((k.clone(), self.known.bytes(&k)?.to_vec()))) {
            if let Content::Task(theirs) = content(&other, &bytes, now) {
                // What is shown holds that one already: every file of a task is merged when it turns up.
                let mut merged = book.tasks[i].clone();
                merged.list.clone_from(&theirs.list);
                // Neither the write of the file that is gone nor the delete of this one that may wait for it.
                book.queue.forget(key);
                book.queue.forget(&other);
                self.known.delete_at_once(&other);
                self.known.pass_on(key, &other);
                if let Some(own) = base {
                    self.known.merged_in(&other, own);
                }
                if !same(&merged, &theirs) || !self.known.says_all(&other) {
                    book.queue.put(other, task_to_json(&merged).into_bytes());
                }
                news.changed |= merged != book.tasks[i];
                book.tasks[i] = merged;
                return;
            }
        }
        let as_it_was = base
            .and_then(|b| read_task(b, &list, on_the_wall(now)).ok())
            .is_some_and(|b| same(&b, &book.tasks[i]));
        // A sync tool may have put it aside, under another name, for a version that did not come.
        if as_it_was && book.typing != Some(id.as_str()) && !self.known.has_copy(key) {
            book.queue.forget(key);
            self.known.let_go(key);
            book.tasks.remove(i);
            news.gone.push(id);
            news.changed = true;
        } else {
            // Edited here (or being typed into now), deleted there: the edit stays.
            book.queue.put(key.to_string(), task_to_json(&book.tasks[i]).into_bytes());
        }
    }

    /// The file `key` was there at the last look.
    fn is_there(&self, key: &str) -> bool {
        self.known.bytes(key).is_some() && !self.known.is_missing(key)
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
            let id = &book.lists[i].id;
            if deleted && book.tasks.iter().any(|t| t.list == *id && self.is_there(&t.key())) {
                // A task somebody put in it is there still: the list keeps its name, colour and place.
                book.queue.put(key, list_to_json(&book.lists[i]).into_bytes());
                i += 1;
            } else if deleted && !used.contains(id) {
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

    /// The files of the tasks as the last look listed them (`others`). A file another device attached under
    /// the same name, which the sync tool gave a name of its own, is listed in the task too. Files left in
    /// the folder of another list, and files that were thrown away with a task that is back, are named for
    /// a move.
    fn adopt_attachments(&mut self, book: &mut Book<'_>, others: &[(String, u64)], news: &mut News) {
        if others.is_empty() {
            return;
        }
        let places: HashMap<String, usize> =
            book.tasks.iter().enumerate().map(|(i, t)| (t.id.clone(), i)).collect();
        let there: BTreeSet<&str> = others.iter().map(|(key, _)| key.as_str()).collect();
        for (key, size) in others {
            if let Some((task, name)) = thrown_away(key) {
                let Some(t) = places.get(task).map(|&i| &book.tasks[i]) else {
                    continue;
                };
                // Of the same size: another file of this name may be on its way.
                let wanted = t.attachments.iter().any(|a| a.name == name && a.size == *size);
                match attachment_key(&t.list, task, name) {
                    Some(home) if wanted && !there.contains(home.as_str()) => news.moves.push((key.clone(), home)),
                    _ => {}
                }
                continue;
            }
            let KeyKind::Attachment { list, task, name } = parse_key(key) else {
                continue;
            };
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
                && !self.listed.contains(key)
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

/// The task and the file name of a file in the trash ([`TRASH`]).
fn thrown_away(key: &str) -> Option<(&str, &str)> {
    let mut parts = key.strip_prefix(TRASH)?.splitn(3, '/');
    let (_list, task, name) = (parts.next()?, parts.next()?, parts.next()?);
    Some((task, name))
}

/// Where the tasks and their files are, by id.
struct Places {
    tasks: HashMap<String, usize>,
    files: HashMap<String, Vec<String>>,
    /// The files each had before they were deleted elsewhere.
    former: HashMap<String, Vec<String>>,
    /// The files each had before somebody deleted them here.
    deleted: HashMap<String, Vec<String>>,
}

impl Places {
    fn of(files: &TaskFiles, book: &Book<'_>) -> Places {
        fn by_id<'a>(keys: impl Iterator<Item = &'a str>) -> HashMap<String, Vec<String>> {
            let mut all: HashMap<String, Vec<String>> = HashMap::new();
            for key in keys {
                if let Some(id) = id_in(key) {
                    all.entry(id).or_default().push(key.to_string());
                }
            }
            all
        }
        Places {
            tasks: book.tasks.iter().enumerate().map(|(i, t)| (t.id.clone(), i)).collect(),
            files: by_id(files.known.keys()),
            former: by_id(files.known.former_keys()),
            deleted: by_id(files.known.deleted_keys()),
        }
    }
}

#[cfg(test)]
#[path = "task_sync_test.rs"]
mod task_sync_test;

#[cfg(test)]
#[path = "task_sync_past_test.rs"]
mod task_sync_past_test;

#[cfg(test)]
#[path = "task_sync_many_test.rs"]
mod task_sync_many_test;

#[cfg(test)]
#[path = "sim_test.rs"]
pub(crate) mod sim;

#[cfg(test)]
#[path = "task_sync_guard_test.rs"]
mod task_sync_guard_test;

#[cfg(test)]
#[path = "task_sync_wild_test.rs"]
mod task_sync_wild_test;

#[cfg(test)]
#[path = "task_sync_later_test.rs"]
mod task_sync_later_test;
