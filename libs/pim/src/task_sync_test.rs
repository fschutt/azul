//! Devices on one task folder: every edit arrives, whatever the order of the saves.

use azul_storage::LocalDrive;
use chrono::{Duration, NaiveDate};

use super::*;
use crate::{
    repeat::Repeat,
    lineage,
    shared_files::{save, Base},
    task::Priority,
    task_merge::{merge_file, TITLE},
    testing::TempDir,
};

pub(super) fn noon() -> DateTime<Utc> {
    NaiveDate::from_ymd_opt(2026, 12, 21).unwrap().and_hms_opt(12, 0, 0).unwrap().and_utc()
}

/// The tests date the changes of other devices by hours and leave the clock of the device that looks where it is. At its look those hours
/// are over.
const LOOKS_LATER: Duration = Duration::hours(26);

/// AzTasks without its window: the lists and tasks one device shows, its queue and its clock.
pub(super) struct Device {
    pub(super) drive: LocalDrive,
    pub(super) lists: Vec<TaskList>,
    pub(super) tasks: Vec<Task>,
    pub(super) settings: Settings,
    pub(super) queue: WriteQueue,
    pub(super) files: TaskFiles,
    pub(super) typing: Option<String>,
    pub(super) clock: DateTime<Utc>,
    /// The number of the window; the next start has the next one.
    window: u64,
}

impl Device {
    pub(super) fn on(dir: &TempDir, clock: DateTime<Utc>) -> Device {
        Device::in_window(dir, clock, azul_storage::ids::random_seed() >> 1)
    }

    /// As [`Device::on`]; two devices with the same numbers do the same.
    pub(super) fn in_window(dir: &TempDir, clock: DateTime<Utc>, window: u64) -> Device {
        let mut d = Device {
            drive: LocalDrive::new(&dir.0),
            lists: Vec::new(),
            tasks: Vec::new(),
            settings: Settings::default(),
            queue: WriteQueue::new(),
            files: TaskFiles::in_window(window),
            typing: None,
            clock,
            window,
        };
        if dir.0.join(TASKS_DIR).is_dir() {
            d.look();
        }
        d
    }

    pub(super) fn take(&mut self, f: impl FnOnce(&mut TaskFiles, &mut Book<'_>, DateTime<Utc>) -> News) -> News {
        let mut book = Book {
            lists: &mut self.lists,
            tasks: &mut self.tasks,
            settings: &mut self.settings,
            queue: &mut self.queue,
            typing: self.typing.as_deref(),
        };
        f(&mut self.files, &mut book, self.clock + LOOKS_LATER)
    }

    /// A scan, taken in.
    pub(super) fn look(&mut self) -> News {
        // The folder is away: the window keeps what it has.
        let Ok(scan) = read(&self.drive, &self.files.stamps(), self.clock) else {
            return News::default();
        };
        self.take(|files, book, now| files.take_scan(book, scan, now))
    }

    /// Forgets the window and reads the folder as a start does.
    pub(super) fn take_all(&mut self) -> News {
        (self.lists, self.tasks) = (Vec::new(), Vec::new());
        self.window += 1;
        (self.queue, self.files) = (WriteQueue::new(), TaskFiles::in_window(self.window));
        self.look()
    }

    /// The queue's writes, taken in.
    pub(super) fn save(&mut self) -> News {
        self.queue.retry();
        let Some(batch) = self.queue.take() else {
            return News::default();
        };
        let saved = save(&self.drive, self.files.checked(batch, &self.queue), merge_file);
        self.queue.finish(saved.failed.clone());
        self.take(|files, book, now| files.take_saved(book, &saved, now))
    }

    /// Scans and saves until nothing is left to do.
    pub(super) fn settle(&mut self) -> News {
        let mut all = News::default();
        for _ in 0..6 {
            for news in [self.look(), self.save()] {
                all.changed |= news.changed;
                all.arrived.extend(news.arrived);
                all.gone.extend(news.gone);
                all.conflicts.extend(news.conflicts);
            }
        }
        assert!(self.queue.is_idle() && self.queue.failures().is_empty(), "{:?}", self.queue);
        all
    }

    pub(super) fn list(&mut self, id: &str) {
        let l = TaskList::new(id.into(), id.to_uppercase(), 1);
        self.queue.put(l.key(), list_to_json(&l).into_bytes());
        self.lists.push(l);
    }

    pub(super) fn add(&mut self, id: &str, list: &str) {
        self.tasks.push(Task::new(id.into(), list.into(), format!("task {id}"), self.clock.naive_utc()));
        self.edit(id, |_| {});
    }

    pub(super) fn task(&self, id: &str) -> &Task {
        self.tasks.iter().find(|t| t.id == id).unwrap_or_else(|| panic!("no task {id}"))
    }

    pub(super) fn edit(&mut self, id: &str, f: impl FnOnce(&mut Task)) {
        self.clock += Duration::minutes(1);
        let now = self.clock;
        let t = self.tasks.iter_mut().find(|t| t.id == id).expect("the task");
        f(t);
        t.touch(now);
        self.queue.put(t.key(), task_to_json(t).into_bytes());
    }

    pub(super) fn move_to(&mut self, id: &str, list: &str) {
        let t = self.tasks.iter_mut().find(|t| t.id == id).expect("the task");
        let from = std::mem::replace(&mut t.list, list.to_string());
        self.clock += Duration::minutes(1);
        t.touch(self.clock);
        let t = t.clone();
        self.files.moved(&mut self.queue, &t, &from);
    }

    pub(super) fn delete(&mut self, id: &str) {
        self.delete_all(&[id]);
    }

    pub(super) fn delete_all(&mut self, ids: &[&str]) {
        let mut keys = Vec::new();
        for id in ids {
            let i = self.tasks.iter().position(|t| t.id == *id).expect("the task");
            keys.push(self.tasks.remove(i).key());
        }
        self.files.delete(&mut self.queue, &keys);
    }
}

/// Two devices that both show the list `home` with the tasks a and b.
pub(super) fn two() -> (TempDir, Device, Device) {
    let dir = TempDir::create();
    let mut x = Device::on(&dir, noon());
    x.list("home");
    x.add("a", "home");
    x.add("b", "home");
    x.save();
    let y = Device::on(&dir, noon());
    assert_eq!((y.lists.len(), y.tasks.len()), (1, 2));
    assert!(y.queue.is_idle(), "nothing to write after a start");
    (dir, x, y)
}

fn agree(x: &mut Device, y: &mut Device) {
    for _ in 0..3 {
        x.settle();
        y.settle();
    }
    let sorted = |d: &Device| {
        let mut tasks = d.tasks.clone();
        tasks.sort_by(|a, b| a.id.cmp(&b.id));
        tasks
    };
    assert_eq!(sorted(x), sorted(y));
    let fresh = Device::on(&TempDirRef(&x.drive).dir(), noon());
    assert_eq!(sorted(&fresh), sorted(x), "the files say the same");
    assert!(fresh.queue.is_idle());
}

/// The folder of a device, for a third one that starts on it (it removes nothing at its end).
struct TempDirRef<'a>(&'a LocalDrive);

impl TempDirRef<'_> {
    fn dir(&self) -> std::mem::ManuallyDrop<TempDir> {
        let path = self.0.local_path("tasks").expect("a folder on disk");
        std::mem::ManuallyDrop::new(TempDir(path.parent().expect("the root").to_path_buf()))
    }
}

#[test]
fn an_edit_does_not_write_over_what_another_device_saved() {
    let (_dir, mut x, mut y) = two();
    x.edit("a", |t| t.title = "Pay rent".into());
    x.save();
    // y has not looked since: its save finds the other version by itself.
    y.edit("a", |t| t.flagged = true);
    let news = y.save();
    assert!(news.changed && news.conflicts.is_empty());
    assert_eq!((y.task("a").title.as_str(), y.task("a").flagged), ("Pay rent", true));
    assert!(x.look().changed);
    assert!(x.task("a").flagged);
    agree(&mut x, &mut y);
}

#[test]
fn a_change_outside_shows_without_an_edit_and_a_new_task_arrives() {
    let (_dir, mut x, mut y) = two();
    x.add("c", "home");
    x.edit("b", |t| t.priority = Priority::High);
    x.save();
    let news = y.look();
    assert_eq!(news.arrived, ["c"]);
    assert_eq!(y.task("b").priority, Priority::High);
    assert!(y.queue.is_idle(), "reading writes nothing");
    assert_eq!(y.look(), News::default());
}

#[test]
fn one_field_changed_on_both_keeps_both_values() {
    let (_dir, mut x, mut y) = two();
    y.clock += Duration::hours(1);
    x.edit("a", |t| t.title = "Rent".into());
    y.edit("a", |t| t.title = "Rent for January".into());
    x.save();
    let news = y.save();
    assert_eq!(news.conflicts, ["a"]);
    agree(&mut x, &mut y);
    assert_eq!(x.task("a").title, "Rent for January");
    assert_eq!(x.task("a").kept.len(), 1);
    assert_eq!((x.task("a").kept[0].field.as_str(), x.task("a").kept[0].value.as_str()), (TITLE, "Rent"));
}

#[test]
fn an_edit_beats_a_delete_whichever_comes_first() {
    let (_dir, mut x, mut y) = two();
    // Edited first, then deleted by a device that has not seen the edit.
    x.edit("a", |t| t.notes = "important".into());
    x.save();
    y.delete("a");
    let news = y.save();
    assert_eq!(news.arrived, ["a"]);
    assert_eq!(y.task("a").notes, "important");
    // Deleted first, then edited.
    x.look();
    x.delete("b");
    x.save();
    y.edit("b", |t| t.flagged = true);
    y.save();
    x.look();
    assert!(x.task("b").flagged);
    // A delete nobody edited against goes through.
    agree(&mut x, &mut y);
    x.delete("b");
    x.save();
    assert!(y.look().gone.is_empty(), "a file may be away for a moment");
    assert_eq!(y.look().gone, ["b"]);
    agree(&mut x, &mut y);
}

/// Two tasks go in one step, and a third one stays. Each goes with all its files: the one too that a move cut short left in the old list.
#[test]
fn tasks_that_are_deleted_together_go_with_every_file_of_each() {
    let (dir, mut x, _) = two();
    x.list("work");
    x.add("c", "home");
    x.save();
    let t = Task { list: "work".into(), notes: "newer".into(), ..x.task("a").clone() };
    x.drive.put(&t.key(), task_to_json(&t).as_bytes()).expect("written");
    let mut z = Device::on(&dir, noon());
    z.delete_all(&["a", "b"]);
    z.settle();
    for (list, id) in [("home", "a"), ("work", "a"), ("home", "b")] {
        assert!(z.drive.get(&task_key(list, id)).is_err(), "{list}/{id}");
    }
    assert_eq!(z.tasks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["c"]);
}

#[test]
fn a_task_moved_on_one_device_and_edited_on_the_other_is_one_task() {
    let (_dir, mut x, mut y) = two();
    x.list("work");
    x.save();
    y.look();
    x.move_to("a", "work");
    y.edit("a", |t| t.notes = "edited".into());
    y.save();
    x.save();
    agree(&mut x, &mut y);
    assert_eq!((x.task("a").list.as_str(), x.task("a").notes.as_str()), ("work", "edited"));
    assert!(x.task("a").kept.is_empty(), "{:?}", x.task("a").kept);
    // The other way round: the move is there first.
    y.move_to("b", "work");
    y.save();
    x.edit("b", |t| t.flagged = true);
    x.save();
    agree(&mut x, &mut y);
    assert_eq!((x.task("b").list.as_str(), x.task("b").flagged), ("work", true));
    assert_eq!(x.tasks.len(), 2);
}

#[test]
fn a_move_that_was_cut_short_is_one_task_after_the_next_start() {
    let (dir, mut x, _) = two();
    x.list("work");
    x.save();
    let t = Task { list: "work".into(), notes: "newer".into(), ..x.task("a").clone() };
    x.drive.put(&t.key(), task_to_json(&t).as_bytes()).unwrap();
    let mut z = Device::on(&dir, noon());
    assert_eq!(z.tasks.len(), 2);
    z.settle();
    assert_eq!(z.task("a").notes, "newer");
    let files = read(&z.drive, &HashMap::new(), noon()).unwrap();
    assert_eq!(files.contents.values().filter(|c| matches!(c, Content::Task(t) if t.id == "a")).count(), 1);
}

#[test]
fn a_half_written_file_changes_nothing_and_loses_nothing() {
    let (_dir, mut x, mut y) = two();
    x.edit("a", |t| t.title = "Pay rent".into());
    let whole = task_to_json(x.task("a")).into_bytes();
    let key = x.task("a").key();
    for cut in [0, 1, whole.len() / 2, whole.len() - 1] {
        x.drive.put(&key, &whole[..cut]).unwrap();
        assert!(!y.look().changed, "cut at {cut}");
        assert_eq!(y.task("a").title, "task a");
    }
    y.edit("a", |t| t.flagged = true);
    y.save();
    assert_eq!(y.queue.failures().len(), 1, "the save waits for the other program");
    x.drive.put(&key, &whole).unwrap();
    y.settle();
    assert_eq!((y.task("a").title.as_str(), y.task("a").flagged), ("Pay rent", true));
}

#[test]
fn the_copies_of_a_sync_tool_go_into_the_task() {
    let (dir, mut x, mut y) = two();
    for (n, name) in [
        "a (conflict phone 2026-12-21)",
        "a (Ann's conflicted copy 2026-12-21)",
        "a.sync-conflict-20261221-101112-ABCDEFG",
        "a-phone",
    ]
    .iter()
    .enumerate()
    {
        let mut copy = x.task("a").clone();
        copy.add_tag(&format!("tag{n}"));
        copy.notes = format!("note {n}");
        copy.touch(noon() + Duration::hours(i64::try_from(n).unwrap()));
        x.drive.put(&format!("tasks/home/{name}.json"), task_to_json(&copy).as_bytes()).unwrap();
    }
    let mut list = x.lists[0].clone();
    list.name = "House".into();
    x.drive.put("tasks/home/list (1).json", list_to_json(&list).as_bytes()).unwrap();
    agree(&mut x, &mut y);
    let t = x.task("a");
    assert_eq!(t.tags.len(), 4);
    let mut notes: Vec<&str> = t.kept.iter().map(|k| k.value.as_str()).collect();
    notes.push(&t.notes);
    notes.sort_unstable();
    assert_eq!(notes, ["note 0", "note 1", "note 2", "note 3"]);
    assert_eq!(x.lists[0].kept[0].value, "House");
    let left: Vec<_> = std::fs::read_dir(dir.0.join("tasks/home")).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(left.len(), 3, "list, a, b: {left:?}");
}

#[test]
fn an_attachment_the_sync_tool_renamed_is_listed() {
    let (_dir, mut x, mut y) = two();
    x.drive.put("tasks/home/a/scan.pdf", b"one").unwrap();
    x.edit("a", |t| t.attachments.push(Attachment { name: "scan.pdf".into(), size: 3 }));
    x.save();
    let copy = "scan (conflict phone 2026-12-21).pdf";
    x.drive.put(&format!("tasks/home/a/{copy}"), b"other").unwrap();
    x.drive.put("tasks/home/a/notes.txt", b"not ours").unwrap();
    agree(&mut x, &mut y);
    let names: Vec<&str> = y.task("a").attachments.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["scan.pdf", copy]);
    // Removed on one device, it does not come back from the other one's listing.
    x.edit("a", |t| t.attachments.truncate(1));
    x.save();
    y.settle();
    assert_eq!(y.task("a").attachments.len(), 1, "its file is still there: x offers Undo");
    x.drive.delete(&format!("tasks/home/a/{copy}")).unwrap();
    agree(&mut x, &mut y);
    assert_eq!(y.task("a").attachments.len(), 1);
}

#[test]
fn both_devices_complete_a_repeating_task_and_one_next_occurrence_stays() {
    let (_dir, mut x, mut y) = two();
    x.edit("a", |t| {
        t.due = Some(noon().date_naive());
        t.repeat = Some(Repeat::daily());
    });
    x.save();
    y.look();
    for d in [&mut x, &mut y] {
        let mut next = None;
        d.edit("a", |t| next = t.complete(t.next_id(), noon().naive_utc(), noon()));
        let next = next.expect("the next occurrence");
        d.queue.put(next.key(), task_to_json(&next).into_bytes());
        d.tasks.push(next);
    }
    x.save();
    y.save();
    agree(&mut x, &mut y);
    assert_eq!(x.tasks.len(), 3);
    assert_eq!(x.tasks.iter().filter(|t| t.repeat.is_some()).count(), 1);
}

#[test]
fn a_task_added_to_a_list_that_was_deleted_meanwhile_keeps_its_list() {
    let (_dir, mut x, mut y) = two();
    y.add("c", "home");
    y.save();
    // x deletes the list with the tasks it knows.
    let keys = x.files.keys_of_list("home");
    assert_eq!(keys.len(), 3);
    for key in keys {
        x.queue.delete(key);
    }
    x.tasks.clear();
    let list = x.lists.remove(0);
    x.files.deleted_list(list);
    x.save();
    agree(&mut x, &mut y);
    assert_eq!(x.tasks.len(), 1);
    assert_eq!(y.lists.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["HOME"]);
}

#[test]
fn a_list_deleted_elsewhere_goes_with_its_tasks() {
    let (_dir, mut x, mut y) = two();
    x.list("work");
    x.save();
    y.look();
    x.delete("a");
    x.delete("b");
    let home = x.lists.remove(0);
    x.queue.delete(home.key());
    x.files.deleted_list(home);
    x.save();
    agree(&mut x, &mut y);
    assert_eq!(y.lists.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), ["work"]);
}

#[test]
fn settings_changed_on_both_sides_are_both_kept() {
    let (_dir, mut x, mut y) = two();
    x.settings.sounds = false;
    x.queue.put(SETTINGS_KEY.into(), settings_to_json(&x.settings).into_bytes());
    x.save();
    y.settings.show_completed = false;
    y.queue.put(SETTINGS_KEY.into(), settings_to_json(&y.settings).into_bytes());
    y.save();
    x.look();
    for d in [&x, &y] {
        assert!(!d.settings.sounds && !d.settings.show_completed);
    }
}

/// A small random generator of the test's own: the same run every time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap_or(0) % n
    }
}

#[test]
fn interleaved_edits_of_two_devices_with_different_clocks_all_arrive() {
    for seed in 1..=12 {
        let (_dir, mut x, mut y) = two();
        // One clock is three days ahead.
        y.clock += Duration::days(3);
        let mut dice = Dice(seed);
        let mut written: Vec<(&str, String)> = Vec::new();
        for n in 0..60 {
            let id = ["a", "b"][dice.roll(2)];
            let d = if dice.roll(2) == 0 { &mut x } else { &mut y };
            match dice.roll(6) {
                0 => {
                    d.look();
                }
                1 | 2 => {
                    d.save();
                }
                3 => {
                    let step = format!("step {n}");
                    d.edit(id, |t| {
                        let id = format!("s{}", t.subtasks.len() + 1);
                        t.subtasks.push(crate::task::Subtask { id, title: step.clone(), done: false });
                    });
                    written.push((id, step));
                }
                4 => {
                    let tag = format!("tag{n}");
                    d.edit(id, |t| {
                        t.add_tag(&tag);
                    });
                    written.push((id, tag));
                }
                _ => {
                    let file = format!("file{n}.pdf");
                    d.edit(id, |t| t.attachments.push(Attachment { name: file.clone(), size: 1 }));
                    written.push((id, file));
                }
            }
        }
        agree(&mut x, &mut y);
        for (id, what) in &written {
            assert!(task_to_json(x.task(id)).contains(what.as_str()), "seed {seed}: {what} of {id} is lost");
        }
    }
}

#[test]
fn thousands_of_tasks_are_read_once_and_a_change_reads_one_file() {
    let dir = TempDir::create();
    let mut x = Device::on(&dir, noon());
    x.list("home");
    for n in 0..5000 {
        x.tasks.push(Task::new(format!("t{n}"), "home".into(), format!("task {n}"), noon().naive_utc()));
        let t = &x.tasks[n];
        // As a program that writes no manifest does: the folder is what is tested here.
        let path = dir.0.join(t.key());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, task_to_json(t)).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(old).unwrap();
    }
    x.tasks.clear();
    x.save();
    let started = azul_storage::testing::Worked::new();
    x.look();
    assert_eq!(x.tasks.len(), 5000);
    assert!(x.queue.is_idle());
    let mut y = Device::on(&dir, noon());
    y.edit("t4711", |t| t.flagged = true);
    y.save();
    let scan = read(&x.drive, &x.files.stamps(), noon()).unwrap();
    assert!(scan.contents.len() <= 2, "{} files read", scan.contents.len());
    let news = x.take(|files, book, now| files.take_scan(book, scan, now));
    assert!(news.changed && news.arrived.is_empty());
    assert!(x.task("t4711").flagged);
    // Not a speed test: only that nothing here is quadratic in the number of tasks.
    assert!(started.elapsed().as_secs() < 60, "{:?}", started.elapsed());
}

/// Everything the folder holds, as `key: text`.
pub(super) fn dump(root: &std::path::Path) -> String {
    let mut out = String::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let path = e.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|x| x == "json") {
                out.push_str(&format!("{}: {}\n", path.display(), std::fs::read_to_string(&path).unwrap_or_default()));
            }
        }
    }
    out
}

/// A drive that is full for one key: the write of it fails, everything else goes through.
struct Full<'a> {
    drive: &'a LocalDrive,
    refuses: String,
}

impl Drive for Full<'_> {
    fn list(&self, r: &azul_storage::ListRequest) -> Result<azul_storage::ListPage, azul_storage::DriveError> {
        self.drive.list(r)
    }
    fn get(&self, key: &str) -> Result<Vec<u8>, azul_storage::DriveError> {
        self.drive.get(key)
    }
    fn get_range(&self, key: &str, range: azul_storage::ByteRange) -> Result<Vec<u8>, azul_storage::DriveError> {
        self.drive.get_range(key, range)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), azul_storage::DriveError> {
        if key == self.refuses {
            return Err(azul_storage::DriveError::Io("the disk is full".into()));
        }
        self.drive.put(key, bytes)
    }
    fn delete(&self, key: &str) -> Result<(), azul_storage::DriveError> {
        self.drive.delete(key)
    }
    fn head(&self, key: &str) -> Result<azul_storage::ObjectInfo, azul_storage::DriveError> {
        self.drive.head(key)
    }
    fn put_if(
        &self,
        key: &str,
        bytes: &[u8],
        condition: &azul_storage::Precondition,
    ) -> Result<Option<String>, azul_storage::DriveError> {
        if key == self.refuses {
            return Err(azul_storage::DriveError::Io("the disk is full".into()));
        }
        self.drive.put_if(key, bytes, condition)
    }
}

/// Dropbox and OneDrive resolve a conflict on x's computer: x's version is renamed to a copy, then
/// the other device's version is downloaded to the file's name. x's app scans between the two steps.
#[test]
fn the_own_edit_renamed_to_a_copy_before_the_other_version_lands_is_not_lost() {
    let (dir, mut x, y) = two();
    let key = x.task("a").key();
    let mut other = y.task("a").clone();
    other.title = "from y".into();
    other.touch(noon() + Duration::hours(1));
    x.edit("a", |t| {
        t.title = "from x".into();
        t.notes = "a page of notes typed on x".into();
    });
    x.save();
    x.look();
    // The tool, step 1: rename.
    let mine = x.drive.get(&key).unwrap();
    x.drive.put("tasks/home/a (x's conflicted copy 2026-12-21).json", &mine).unwrap();
    x.drive.delete(&key).unwrap();
    x.look();
    x.save();
    // Step 2: the download is there.
    x.drive.put(&key, task_to_json(&other).as_bytes()).unwrap();
    x.settle();
    assert!(dump(&dir.0).contains("a page of notes typed on x"), "the notes typed on x are in no file");
}

/// Both steps are done before the look.
#[test]
fn the_own_edit_as_a_copy_beside_the_other_version_is_not_lost() {
    let (dir, mut x, y) = two();
    let key = x.task("a").key();
    let mut other = y.task("a").clone();
    other.title = "from y".into();
    other.touch(noon() + Duration::hours(1));
    x.edit("a", |t| t.notes = "a page of notes typed on x".into());
    x.save();
    x.look();
    let mine = x.drive.get(&key).unwrap();
    x.drive.put("tasks/home/a (x's conflicted copy 2026-12-21).json", &mine).unwrap();
    x.drive.put(&key, task_to_json(&other).as_bytes()).unwrap();
    x.settle();
    assert!(dump(&dir.0).contains("a page of notes typed on x"));
}

/// As P1, but the copy is there before the file's name is given to the other version (a tool that
/// copies first): the file still holds x's version at the look.
#[test]
fn a_copy_made_while_the_file_still_has_the_own_version_is_not_lost() {
    let (dir, mut x, y) = two();
    let key = x.task("a").key();
    let mut other = y.task("a").clone();
    other.title = "from y".into();
    other.touch(noon() + Duration::hours(1));
    x.edit("a", |t| t.notes = "a page of notes typed on x".into());
    x.save();
    x.look();
    let mine = x.drive.get(&key).unwrap();
    x.drive.put("tasks/home/a (x's conflicted copy 2026-12-21).json", &mine).unwrap();
    x.look();
    x.save();
    x.drive.put(&key, task_to_json(&other).as_bytes()).unwrap();
    x.settle();
    assert!(dump(&dir.0).contains("a page of notes typed on x"), "the notes typed on x are in no file");
}

/// Only y edits: it clears fields and moves the task. x looks while the new file is there and the old
/// one not gone yet (between the two steps of y's save, or as a sync tool delivers them). x edited nothing.
#[test]
fn a_move_with_cleared_fields_is_not_undone_by_a_device_that_only_looked() {
    let (_dir, mut x, mut y) = two();
    x.list("work");
    x.edit("a", |t| {
        t.due = NaiveDate::from_ymd_opt(2026, 12, 24);
        t.flagged = true;
        t.notes = "old notes".into();
        t.add_tag("urgent");
        t.subtasks.push(crate::task::Subtask { id: "s1".into(), title: "a step".into(), done: false });
    });
    x.save();
    x.look();
    y.settle();
    y.clock = x.clock + Duration::minutes(5);
    y.edit("a", |t| {
        t.due = None;
        t.flagged = false;
        t.notes.clear();
        t.tags.clear();
        t.subtasks.clear();
    });
    y.move_to("a", "work");
    // y's save, step 1: the new file.
    let t = y.task("a").clone();
    y.drive.put(&t.key(), task_to_json(&t).as_bytes()).unwrap();
    x.look();
    x.save();
    // Step 2: the old file goes.
    y.save();
    for _ in 0..3 {
        x.settle();
        y.settle();
    }
    let t = y.task("a");
    assert!(
        t.due.is_none() && !t.flagged && t.notes.is_empty() && t.tags.is_empty() && t.subtasks.is_empty(),
        "what y cleared is back"
    );
}

/// Two moves in one batch (the second came while a scan or a batch was on its way), and the disk is
/// full for the last file.
#[test]
fn a_task_moved_twice_with_a_full_disk_keeps_a_file() {
    let (dir, mut x, _y) = two();
    x.list("work");
    x.list("third");
    x.edit("a", |t| t.notes = "the only copy".into());
    x.save();
    x.look();
    x.move_to("a", "work");
    x.move_to("a", "third");
    let batch = x.queue.take().expect("a batch");
    let checked = x.files.checked(batch, &x.queue);
    let full = Full { drive: &x.drive, refuses: "tasks/third/a.json".into() };
    let saved = save(&full, checked, merge_file);
    assert!(!saved.failed.is_empty());
    assert!(dump(&dir.0).contains("the only copy"), "the task is in no file");
}

/// The base is taken from the file before last when the last one is still there.
#[test]
fn a_second_move_that_takes_a_change_back_is_not_undone() {
    let (_dir, mut x, mut y) = two();
    x.list("work");
    x.list("third");
    x.save();
    y.settle();
    y.edit("a", |t| {
        t.flagged = true;
        t.title = "Call Bo".into();
    });
    y.move_to("a", "work");
    y.save();
    x.look();
    x.look();
    x.settle();
    assert!(x.task("a").flagged);
    // y takes both back and moves the task on.
    y.edit("a", |t| {
        t.flagged = false;
        t.title = "task a".into();
    });
    y.move_to("a", "third");
    let t = y.task("a").clone();
    y.drive.put(&t.key(), task_to_json(&t).as_bytes()).unwrap();
    x.look();
    x.save();
    y.save();
    for _ in 0..3 {
        x.settle();
        y.settle();
    }
    let t = y.task("a");
    assert!(!t.flagged && t.title == "task a", "what y changed back is changed again");
}

/// A sync tool's copy, both devices offline: x cleared the due day and a tag, y wrote the title.
#[test]
fn a_copy_does_not_bring_back_what_a_device_cleared() {
    let (_dir, mut x, mut y) = two();
    x.edit("a", |t| {
        t.due = NaiveDate::from_ymd_opt(2026, 12, 24);
        t.add_tag("urgent");
    });
    x.save();
    x.look();
    y.settle();
    let base = y.task("a").clone();
    // y, offline: another title. x: clears the day, removes the tag; the later one.
    let mut from_y = base.clone();
    from_y.title = "New title from y".into();
    from_y.touch(noon() + Duration::hours(1));
    let mut from_x = base.clone();
    from_x.due = None;
    from_x.tags.clear();
    from_x.touch(noon() + Duration::hours(2));
    let line = lineage::version_of(&x.drive.get(&base.key()).unwrap()).line;
    let file = |t: &Task| lineage::made_from(task_to_json(t).as_bytes(), &line);
    x.drive.put(&base.key(), &file(&from_y)).unwrap();
    x.drive.put("tasks/home/a (x's conflicted copy 2026-12-21).json", &file(&from_x)).unwrap();
    for _ in 0..3 {
        x.settle();
        y.settle();
    }
    let t = x.task("a");
    assert_eq!(t.title, "New title from y", "only y changed the title");
    assert!(t.due.is_none() && t.tags.is_empty(), "only x changed the day and the tags");
}

/// The tool delivers an old version of the file again.
#[test]
fn an_old_version_delivered_again_changes_nothing() {
    let (dir, mut x, _y) = two();
    let key = x.task("a").key();
    let old = x.drive.get(&key).unwrap();
    x.edit("a", |t| t.notes = "written today".into());
    x.save();
    x.look();
    x.drive.put(&key, &old).unwrap();
    x.settle();
    assert!(x.task("a").kept.is_empty());
    assert!(dump(&dir.0).contains("written today"), "the edit is in no file, and nobody was told");
}

/// x deletes a list, y had put a task in it. x is closed. y shows the list, and is closed.
#[test]
fn the_list_of_a_surviving_task_keeps_its_name() {
    let (dir, mut x, mut y) = two();
    y.add("c", "home");
    y.save();
    for key in x.files.keys_of_list("home") {
        x.queue.delete(key);
    }
    x.tasks.clear();
    let list = x.lists.remove(0);
    x.files.deleted_list(list);
    x.save();
    y.settle();
    assert_eq!(y.tasks.len(), 1);
    let z = Device::on(&dir, noon());
    let names: Vec<_> = z.lists.iter().map(|l| l.name.clone()).collect();
    assert_eq!(names, ["HOME"]);
}

/// AzMail read the store at its start. AzTasks renamed the task, cleared its day and moved it. Then the task is
/// ticked off in AzMail (`FileJob::PutTask`).
#[test]
fn a_task_ticked_off_in_a_to_do_bar_after_it_was_moved_and_cleared_stays_so() {
    let (_dir, mut x, _y) = two();
    x.list("work");
    x.edit("a", |t| {
        t.due = NaiveDate::from_ymd_opt(2026, 12, 24);
        t.add_tag("urgent");
    });
    x.save();
    x.look();
    let mail_before = x.task("a").clone();
    x.edit("a", |t| {
        t.title = "Renamed in AzTasks".into();
        t.due = None;
        t.tags.clear();
    });
    x.move_to("a", "work");
    x.save();
    x.look();
    let mut mail = mail_before.clone();
    let ticked = noon() + Duration::hours(5);
    mail.complete(mail.next_id(), ticked.naive_utc(), ticked);
    let saved = save(
        &x.drive,
        vec![Checked::alone(
            Write::Put { key: mail.key(), bytes: task_to_json(&mail).into_bytes() },
            Base::Bytes(task_to_json(&mail_before).into_bytes()),
        )],
        merge_file,
    );
    assert!(saved.failed.is_empty());
    x.settle();
    let t = x.task("a");
    assert_eq!((t.title.as_str(), t.list.as_str()), ("Renamed in AzTasks", "work"));
    assert!(t.due.is_none() && t.tags.is_empty());
}

/// More lost values than a task keeps.
#[test]
fn many_kept_notes_do_not_push_out_a_title() {
    let (_dir, x, _y) = two();
    let base = x.task("a").clone();
    let mut a = base.clone();
    a.title = "Title A".into();
    a.touch(noon() + Duration::hours(2));
    let mut b = base.clone();
    b.title = "Title B".into();
    b.touch(noon() + Duration::hours(1));
    let (mut t, _) = crate::task_merge::merge_tasks(Some(&base), &a, &b, false, noon() + Duration::hours(3));
    assert!(t.kept.iter().any(|k| k.value == "Title B"));
    // Both devices type notes: each save finds the other one's.
    for n in 0..32 {
        let was = t.clone();
        let mut mine = was.clone();
        mine.notes = format!("mine {n}");
        let mut theirs = was.clone();
        theirs.notes = format!("theirs {n}");
        t = crate::task_merge::merge_tasks(Some(&was), &mine, &theirs, true, noon() + Duration::hours(3)).0;
    }
    assert!(t.kept.iter().any(|k| k.value == "Title B"), "the other title is gone without a word");
}

/// The user types notes on x while the save finds newer notes of y; x stops typing there.
#[test]
fn typed_notes_and_a_newer_version_met_in_the_save_are_both_there() {
    let (dir, mut x, mut y) = two();
    y.clock += Duration::days(1);
    y.edit("a", |t| t.notes = "from y".into());
    y.save();
    x.typing = Some("a".into());
    x.edit("a", |t| t.notes = "typed on x".into());
    x.save();
    x.settle();
    let all = dump(&dir.0);
    assert!(all.contains("from y") && all.contains("typed on x"));
}

/// A crash after the new file of a move was written, before the old one was deleted: a step was removed too.
#[test]
fn a_move_cut_short_does_not_bring_back_a_removed_step() {
    let (dir, mut x, _) = two();
    x.list("work");
    x.edit("a", |t| t.subtasks.push(crate::task::Subtask { id: "s1".into(), title: "a step".into(), done: false }));
    x.save();
    let mut t = x.task("a").clone();
    t.list = "work".into();
    t.subtasks.clear();
    t.touch(x.clock + Duration::minutes(5));
    let was = lineage::version_of(&x.drive.get("tasks/home/a.json").unwrap());
    x.drive.put(&t.key(), &lineage::made_from(task_to_json(&t).as_bytes(), &was.line)).unwrap();
    let mut z = Device::on(&dir, noon());
    z.settle();
    assert!(z.task("a").subtasks.is_empty());
}

/// The same by a program that does not say what it made the file from: the step may be new in the old file. It stays, and
/// the window says that there were two versions.
#[test]
fn a_move_cut_short_without_a_line_is_told() {
    let (dir, mut x, _) = two();
    x.list("work");
    x.edit("a", |t| t.subtasks.push(crate::task::Subtask { id: "s1".into(), title: "a step".into(), done: false }));
    x.save();
    let mut t = x.task("a").clone();
    t.list = "work".into();
    t.subtasks.clear();
    t.touch(x.clock + Duration::minutes(5));
    x.drive.put(&t.key(), task_to_json(&t).as_bytes()).unwrap();
    let mut z = Device::on(&dir, noon());
    let told = z.take_all().conflicts;
    z.settle();
    assert_eq!((z.task("a").subtasks.len(), told), (1, vec!["a".to_string()]));
}

/// y moves a task, x (which has not looked) edits it later. Both look before either writes, again and again.
#[test]
fn a_move_and_a_later_edit_come_to_rest() {
    let (_dir, mut x, mut y) = two();
    x.list("work");
    x.save();
    y.settle();
    y.move_to("b", "work");
    y.save();
    x.clock = y.clock + Duration::hours(1);
    x.edit("b", |t| t.flagged = true);
    x.save();
    let mut quiet = 0;
    for _round in 0..24 {
        y.look();
        x.look();
        let busy = !x.queue.is_idle() || !y.queue.is_idle();
        y.save();
        x.save();
        quiet = if busy { 0 } else { quiet + 1 };
    }
    assert!(quiet > 3, "the two devices write for ever");
    assert_eq!((x.task("b").list.as_str(), y.task("b").list.as_str()), ("work", "work"), "only y chose a list");
    assert!(x.task("b").flagged && y.task("b").flagged);
}

/// Two devices attached a file of one name; the tool renamed one of them, in the words of its language or its own.
#[test]
fn attachments_renamed_by_any_sync_tool_are_listed() {
    let mut lost = Vec::new();
    for copy in [
        "scan (Ann's conflicted copy 2026-12-21).pdf",
        "scan (In Konflikt stehende Kopie von LAPTOP 2026-12-21).pdf",
        "scan-LAPTOP.pdf",
        "scan (1).pdf",
        "scan 2.pdf",
    ] {
        let (_dir, mut x, mut y) = two();
        x.drive.put("tasks/home/a/scan.pdf", b"one").unwrap();
        x.edit("a", |t| t.attachments.push(Attachment { name: "scan.pdf".into(), size: 3 }));
        x.save();
        x.drive.put(&format!("tasks/home/a/{copy}"), b"other").unwrap();
        x.settle();
        y.settle();
        if !y.task("a").attachments.iter().any(|a| a.name == copy) {
            lost.push(copy);
        }
    }
    assert!(lost.is_empty(), "in the folder, in no task: {lost:?}");
}

/// The disk goes away while its mount point stays (a folder in /mnt, a share): the user edits, the disk is back.
#[test]
fn an_edit_while_the_disk_was_away_is_kept() {
    let (dir, mut x, _y) = two();
    x.look();
    std::fs::rename(dir.0.join("tasks"), dir.0.join("the-disk")).unwrap();
    std::fs::create_dir_all(dir.0.join("tasks")).unwrap();
    assert!(read(&x.drive, &x.files.stamps(), noon()).is_err());
    x.edit("a", |t| t.notes = "written while it was away".into());
    x.save();
    x.look();
    x.look();
    let shown_while_away = x.tasks.len();
    // The disk is back over the mount point.
    std::fs::rename(dir.0.join("tasks"), dir.0.join("under-the-mount-point")).unwrap();
    std::fs::rename(dir.0.join("the-disk"), dir.0.join("tasks")).unwrap();
    x.settle();
    assert_eq!(shown_while_away, 2, "the other tasks left the window");
    assert!(x.task("a").notes.contains("written while"), "the edit is gone from the window and from the disk");
}

/// y runs a newer app, whose file x cannot read. x deletes the task, and takes the delete back.
#[test]
fn an_undone_delete_does_not_write_over_a_newer_apps_file() {
    let (_dir, mut x, _y) = two();
    x.look();
    let key = x.task("a").key();
    let newer = task_to_json(x.task("a")).replace("\"version\": 1", "\"version\": 99").replace("task a", "what the newer app wrote");
    assert!(newer.contains("99"));
    x.drive.put(&key, newer.as_bytes()).unwrap();
    x.look();
    let t = x.task("a").clone();
    x.delete("a");
    x.save();
    assert!(x.drive.get(&key).is_ok(), "the file stays");
    // Undo.
    x.tasks.push(t);
    x.edit("a", |_| {});
    x.save();
    let now = String::from_utf8(x.drive.get(&key).unwrap()).unwrap();
    assert!(now.contains("what the newer app wrote"), "the newer app's file was written over");
}

/// Both devices run; x's own version becomes the copy; y (whose version won) is closed. As P1 with the copy
/// arriving in the same scan as the other version, for a list's name.
#[test]
fn a_list_name_that_became_a_copy_is_not_lost() {
    let (dir, mut x, _y) = two();
    let mut other = x.lists[0].clone();
    other.name = "from y".into();
    x.lists[0].name = "from x".into();
    x.queue.put(x.lists[0].key(), list_to_json(&x.lists[0]).into_bytes());
    x.save();
    x.look();
    let mine = x.drive.get("tasks/home/list.json").unwrap();
    x.drive.put("tasks/home/list (x's conflicted copy).json", &mine).unwrap();
    x.look();
    x.save();
    x.drive.put("tasks/home/list.json", list_to_json(&other).as_bytes()).unwrap();
    x.settle();
    assert!(dump(&dir.0).contains("from x"), "the name given on x is in no file");
}

/// Without a word about what they were made from (another program's files) nothing is lost either: the
/// filled values are shown or kept.
#[test]
fn a_copy_that_says_nothing_of_its_past_loses_no_value() {
    let (dir, mut x, mut y) = two();
    let base = x.task("a").clone();
    let mut from_y = base.clone();
    from_y.title = "New title from y".into();
    from_y.touch(noon() + Duration::hours(1));
    let mut from_x = base.clone();
    from_x.title = "New title from x".into();
    from_x.notes = "notes from x".into();
    from_x.touch(noon() + Duration::hours(2));
    x.drive.put(&base.key(), task_to_json(&from_y).as_bytes()).unwrap();
    x.drive.put("tasks/home/a (1).json", task_to_json(&from_x).as_bytes()).unwrap();
    agree(&mut x, &mut y);
    let all = dump(&dir.0);
    for text in ["New title from y", "New title from x", "notes from x"] {
        assert!(all.contains(text), "{text}");
    }
    assert!(!dir.0.join("tasks/home/a (1).json").exists(), "it is in the task now");
}

/// The attachments of a task that was deleted here and edited there come back out of the trash.
#[test]
fn a_task_that_comes_back_gets_its_files_back() {
    let (_dir, mut x, _y) = two();
    x.edit("a", |t| t.attachments.push(Attachment { name: "scan.pdf".into(), size: 3 }));
    x.save();
    x.drive.put("tasks/.trash/home/a/scan.pdf", b"one").unwrap();
    x.drive.put("tasks/.trash/home/a/other.pdf", b"removed by the user").unwrap();
    assert_eq!(x.look().moves, [("tasks/.trash/home/a/scan.pdf".to_string(), "tasks/home/a/scan.pdf".to_string())]);
    x.drive.put("tasks/home/a/scan.pdf", b"one").unwrap();
    assert!(x.look().moves.is_empty());
}

/// An app that writes one task without reading them all finds it in the list it was moved to.
#[test]
fn a_moved_task_is_found_in_its_new_list() {
    let (_dir, mut x, _y) = two();
    x.list("work");
    x.move_to("a", "work");
    x.save();
    assert_eq!(key_now(&x.drive, "tasks/home/a.json"), "tasks/work/a.json");
    assert_eq!(key_now(&x.drive, "tasks/home/b.json"), "tasks/home/b.json");
    assert_eq!(key_now(&x.drive, "tasks/home/nobody.json"), "tasks/home/nobody.json");
}
