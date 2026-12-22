//! Devices on one task folder: every edit arrives, whatever the order of the saves.

use azul_storage::LocalDrive;
use chrono::{Duration, NaiveDate};

use super::*;
use crate::{
    repeat::Repeat,
    shared_files::save,
    task::Priority,
    task_merge::{merge_file, TITLE},
    testing::TempDir,
};

fn noon() -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, 21).unwrap().and_hms_opt(12, 0, 0).unwrap()
}

/// AzTasks without its window: the lists and tasks one device shows, its queue and its clock.
struct Device {
    drive: LocalDrive,
    lists: Vec<TaskList>,
    tasks: Vec<Task>,
    settings: Settings,
    queue: WriteQueue,
    files: TaskFiles,
    typing: Option<String>,
    clock: NaiveDateTime,
}

impl Device {
    fn on(dir: &TempDir, clock: NaiveDateTime) -> Device {
        let mut d = Device {
            drive: LocalDrive::new(&dir.0),
            lists: Vec::new(),
            tasks: Vec::new(),
            settings: Settings::default(),
            queue: WriteQueue::new(),
            files: TaskFiles::new(),
            typing: None,
            clock,
        };
        if dir.0.join(TASKS_DIR).is_dir() {
            d.look();
        }
        d
    }

    fn take(&mut self, f: impl FnOnce(&mut TaskFiles, &mut Book<'_>, NaiveDateTime) -> News) -> News {
        let mut book = Book {
            lists: &mut self.lists,
            tasks: &mut self.tasks,
            settings: &mut self.settings,
            queue: &mut self.queue,
            typing: self.typing.as_deref(),
        };
        f(&mut self.files, &mut book, self.clock)
    }

    /// A scan, taken in.
    fn look(&mut self) -> News {
        let scan = read(&self.drive, &self.files.stamps(), self.clock).expect("a scan");
        self.take(|files, book, now| files.take_scan(book, scan, now))
    }

    /// The queue's writes, taken in.
    fn save(&mut self) -> News {
        self.queue.retry();
        let Some(batch) = self.queue.take() else {
            return News::default();
        };
        let saved = save(&self.drive, self.files.checked(batch, &self.queue), merge_file);
        self.queue.finish(saved.failed.clone());
        self.take(|files, book, now| files.take_saved(book, &saved, now))
    }

    /// Scans and saves until nothing is left to do.
    fn settle(&mut self) -> News {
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

    fn list(&mut self, id: &str) {
        let l = TaskList::new(id.into(), id.to_uppercase(), 1);
        self.queue.put(l.key(), list_to_json(&l).into_bytes());
        self.lists.push(l);
    }

    fn add(&mut self, id: &str, list: &str) {
        self.tasks.push(Task::new(id.into(), list.into(), format!("task {id}"), self.clock));
        self.edit(id, |_| {});
    }

    fn task(&self, id: &str) -> &Task {
        self.tasks.iter().find(|t| t.id == id).unwrap_or_else(|| panic!("no task {id}"))
    }

    fn edit(&mut self, id: &str, f: impl FnOnce(&mut Task)) {
        self.clock += Duration::minutes(1);
        let now = self.clock;
        let t = self.tasks.iter_mut().find(|t| t.id == id).expect("the task");
        f(t);
        t.touch(now);
        self.queue.put(t.key(), task_to_json(t).into_bytes());
    }

    fn move_to(&mut self, id: &str, list: &str) {
        let t = self.tasks.iter_mut().find(|t| t.id == id).expect("the task");
        let from = std::mem::replace(&mut t.list, list.to_string());
        self.clock += Duration::minutes(1);
        t.touch(self.clock);
        let t = t.clone();
        self.files.moved(&mut self.queue, &t, &from);
    }

    fn delete(&mut self, id: &str) {
        let i = self.tasks.iter().position(|t| t.id == id).expect("the task");
        let t = self.tasks.remove(i);
        self.queue.delete(t.key());
    }
}

/// Two devices that both show the list `home` with the tasks a and b.
fn two() -> (TempDir, Device, Device) {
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
        t.due = Some(noon().date());
        t.repeat = Some(Repeat::daily());
    });
    x.save();
    y.look();
    for d in [&mut x, &mut y] {
        let mut next = None;
        d.edit("a", |t| next = t.complete(t.next_id(), noon()));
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
        x.tasks.push(Task::new(format!("t{n}"), "home".into(), format!("task {n}"), noon()));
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
    let started = std::time::Instant::now();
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
