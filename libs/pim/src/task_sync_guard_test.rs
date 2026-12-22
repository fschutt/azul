//! Tasks when a save takes long, a write fails, a device slept for weeks or a delete is undone: the cases of the review of
//! 22 December.

use azul_storage::{Drive, LocalDrive};
use chrono::Duration;

use super::{
    task_sync_past_test::files,
    task_sync_test::{dump, noon, two, Device},
    *,
};
use crate::{
    lineage,
    shared_files::rough::Rough,
    shared_files::{save, Checked, Saved},
    task_merge::merge_file,
    testing::TempDir,
};

const HOME: &str = "tasks/home/a.json";
const WORK: &str = "tasks/work/a.json";
const COPY: &str = "tasks/home/a (y's conflicted copy 2026-12-21).json";

pub(super) fn begin(d: &mut Device) -> Vec<Checked> {
    d.queue.retry();
    let batch = d.queue.take().unwrap_or_default();
    d.files.checked(batch, &d.queue)
}

pub(super) fn end(d: &mut Device, saved: &Saved) -> News {
    d.queue.finish(saved.failed.clone());
    d.take(|files, book, now| files.take_saved(book, saved, now))
}

fn undo(d: &mut Device, t: Task) {
    let id = t.id.clone();
    d.tasks.push(t);
    d.edit(&id, |_| {});
}

fn on_disk(d: &Device, words: &str) -> bool {
    files(d).values().any(|b| String::from_utf8_lossy(b).contains(words))
}

/// The user moves the task while the save of an edit is on its way. The file in the new list cannot be written:
/// the old one has to stay.
#[test]
fn moved_during_a_save_and_the_new_file_fails() {
    let (dir, mut x, _y) = two();
    x.list("work");
    x.save();
    x.edit("a", |t| t.notes = "typed on x".into());
    let batch = begin(&mut x);
    let saved = save(&x.drive, batch, merge_file);
    x.move_to("a", "work");
    end(&mut x, &saved);
    let rough = Rough::new(LocalDrive::new(&dir.0), 1);
    rough.state.lock().unwrap().stuck.push(WORK.into());
    let batch = begin(&mut x);
    let saved = save(&rough, batch, merge_file);
    end(&mut x, &saved);
    assert!(on_disk(&x, "typed on x"), "no file of the task: {:?}, failed {:?}", files(&x).keys(), x.queue.failures());
}

/// Control: the same without a save on its way.
#[test]
fn control_moved_and_the_new_file_fails() {
    let (dir, mut x, _y) = two();
    x.list("work");
    x.edit("a", |t| t.notes = "typed on x".into());
    x.save();
    x.move_to("a", "work");
    let rough = Rough::new(LocalDrive::new(&dir.0), 1);
    rough.state.lock().unwrap().stuck.push(WORK.into());
    let batch = begin(&mut x);
    let saved = save(&rough, batch, merge_file);
    end(&mut x, &saved);
    assert!(on_disk(&x, "typed on x"));
}

/// As the one before, and everything can be written: the new file has to name the old one, or another device merges the two
/// without a common version, and what was cleared is back.
#[test]
fn moved_during_a_save_the_new_file_names_the_old() {
    let (_dir, mut x, mut y) = two();
    x.list("work");
    x.edit("a", |t| {
        t.add_tag("urgent");
    });
    x.settle();
    y.settle();
    x.edit("a", |t| t.tags.clear());
    let batch = begin(&mut x);
    let saved = save(&x.drive, batch, merge_file);
    let was = lineage::version_of(&x.drive.get(HOME).unwrap());
    x.move_to("a", "work");
    end(&mut x, &saved);
    x.save();
    let now = lineage::version_of(&x.drive.get(WORK).unwrap());
    let named = was.is_held_by(&now);
    let news = y.settle();
    let y_tags = y.task("a").tags.clone();
    let news_x = x.settle();
    assert!(
        named && y_tags.is_empty() && x.task("a").tags.is_empty(),
        "names it {named}, y shows {y_tags:?} told {:?}, x shows {:?} told {:?}",
        news.conflicts, x.task("a").tags, news_x.conflicts
    );
}

/// Moved, and moved back while the first move is being written; the second one fails.
#[test]
fn moved_back_during_the_move_and_the_file_fails() {
    let (dir, mut x, _y) = two();
    x.list("work");
    x.edit("a", |t| t.notes = "typed on x".into());
    x.save();
    x.move_to("a", "work");
    let batch = begin(&mut x);
    let saved = save(&x.drive, batch, merge_file);
    x.move_to("a", "home");
    end(&mut x, &saved);
    let rough = Rough::new(LocalDrive::new(&dir.0), 1);
    rough.state.lock().unwrap().stuck.push(HOME.into());
    let batch = begin(&mut x);
    let saved = save(&rough, batch, merge_file);
    end(&mut x, &saved);
    assert!(on_disk(&x, "typed on x"), "no file of the task: {:?}, failed {:?}", files(&x).keys(), x.queue.failures());
}

/// A tag is taken away and saved, the task deleted and the delete undone. Another device saw none of it.
#[test]
fn undo_of_a_delete_brings_nothing_back() {
    undone(false);
}

/// The same, and the other device has a later edit of its own.
#[test]
fn undo_of_a_delete_beside_a_later_edit() {
    undone(true);
}

fn undone(later: bool) {
    {
        let (_dir, mut x, mut y) = two();
        x.edit("a", |t| {
            t.add_tag("urgent");
            t.add_tag("kept");
        });
        x.settle();
        y.settle();
        if later {
            y.clock += Duration::hours(5);
            y.edit("a", |t| t.flagged = true);
        }
        x.edit("a", |t| t.tags.retain(|t| t != "urgent"));
        x.save();
        let t = x.task("a").clone();
        x.delete("a");
        x.save();
        undo(&mut x, t);
        x.save();
        let mut told = y.look().conflicts;
        told.extend(y.settle().conflicts);
        let told_x = x.settle().conflicts;
        assert!(
            !y.task("a").tags.contains(&"urgent".to_string()),
            "later {later}: the tag is back on y {:?}, told {told:?}; x shows {:?}, told {told_x:?}",
            y.task("a").tags, x.task("a").tags
        );
    }
}

/// AzTasks starts and finds a copy. The copy's edit is the older one: the window shows its own version, the
/// clearing of the copy is undone. It has to say so.
#[test]
fn a_copy_met_at_the_start_that_is_older_is_told() {
    let (dir, mut x, _y) = two();
    x.edit("a", |t| {
        t.add_tag("urgent");
    });
    x.settle();
    let was = lineage::version_of(&x.drive.get(HOME).unwrap());
    let mut from_y = x.task("a").clone();
    from_y.tags.clear();
    from_y.touch(x.clock + Duration::minutes(1));
    x.clock += Duration::hours(3);
    x.edit("a", |t| t.notes = "typed on x".into());
    x.save();
    x.drive.put(COPY, &lineage::made_from(task_to_json(&from_y).as_bytes(), &was.line)).unwrap();
    let mut z = Device::on(&dir, noon());
    let mut told = z.take_all().conflicts;
    told.extend(z.settle().conflicts);
    assert!(!dump(&dir.0).contains("conflicted"), "the copy is still there");
    assert!(z.task("a").tags.is_empty() || !told.is_empty(), "the tag is back, the copy is gone, nothing is said");
}

/// A copy with notes is merged in the window, its save fails, the user deletes the task. Another device had edited
/// it, so it is back - without the copy's notes. After the next edit the copy must not go.
#[test]
fn a_copy_named_by_a_window_that_forgot_it() {
    let (dir, mut x, _y) = two();
    let was = lineage::version_of(&x.drive.get(HOME).unwrap());
    let task = x.task("a").clone();
    let mut from_z = task.clone();
    from_z.notes = "a page typed on z".into();
    from_z.touch(noon() + Duration::hours(1));
    let mut from_y = task;
    from_y.flagged = true;
    from_y.touch(noon() + Duration::hours(2));
    x.drive.put(COPY, &lineage::made_from(task_to_json(&from_z).as_bytes(), &was.line)).unwrap();
    x.look();
    assert_eq!(x.task("a").notes, "a page typed on z");
    let rough = Rough::new(LocalDrive::new(&dir.0), 1);
    rough.state.lock().unwrap().stuck.push(HOME.into());
    let batch = begin(&mut x);
    let saved = save(&rough, batch, merge_file);
    end(&mut x, &saved);
    x.delete("a");
    x.drive.put(HOME, &lineage::made_from(task_to_json(&from_y).as_bytes(), &was.line)).unwrap();
    let news = x.save();
    assert_eq!(news.arrived, ["a"]);
    x.settle();
    let shown = x.task("a").notes.clone();
    x.edit("a", |t| {
        t.add_tag("later");
    });
    x.settle();
    assert!(on_disk(&x, "a page typed on z"), "the notes of z are in no file; shown after the return: {shown:?}; files {:?}", files(&x).keys());
}

/// Two copies of one file arrive in one look; the second was made from the first and takes a tag away again.
#[test]
fn two_copies_at_once_one_made_from_the_other() {
    for order in [["1", "2"], ["2", "1"]] {
        let (_dir, mut x, _y) = two();
        let was = lineage::version_of(&x.drive.get(HOME).unwrap());
        let mut t = x.task("a").clone();
        x.edit("a", |t| t.notes = "typed on x".into());
        x.save();
        t.add_tag("wrong");
        t.touch(noon() + Duration::hours(1));
        let one = lineage::made_from(task_to_json(&t).as_bytes(), &was.line);
        t.tags.clear();
        t.touch(noon() + Duration::hours(2));
        let two = lineage::made_from(task_to_json(&t).as_bytes(), &lineage::version_of(&one).line);
        x.drive.put(&format!("tasks/home/a (copy {}).json", order[0]), &one).unwrap();
        x.drive.put(&format!("tasks/home/a (copy {}).json", order[1]), &two).unwrap();
        let mut told = x.look().conflicts;
        told.extend(x.settle().conflicts);
        assert!(x.task("a").tags.is_empty() || !told.is_empty(), "{order:?}: the tag that y took away again is back, nothing is said");
    }
}

/// x's computer sleeps with AzTasks open. y clears the task; then the task is edited in `starts` runs of AzTasks.
/// Nothing was typed on x.
fn asleep(starts: usize) -> (usize, Vec<String>, Vec<String>, Vec<String>) {
    let (dir, mut x, mut y) = two();
    y.edit("a", |t| {
        t.add_tag("urgent");
        t.notes = "old".into();
    });
    y.settle();
    x.settle();
    y.edit("a", |t| t.tags.clear());
    y.save();
    let mut z = Device::on(&dir, noon());
    for n in 0..starts {
        z = Device::on(&dir, z.clock);
        for part in 0..2 {
            z.edit("a", |t| t.notes = format!("run {n:02} part {part}"));
            z.save();
        }
    }
    let line = String::from_utf8(x.drive.get(HOME).unwrap()).unwrap();
    let runs = line.lines().find(|l| l.contains("\"made\"")).unwrap().split_whitespace().count() - 2;
    let mut told = x.look().conflicts;
    told.extend(x.settle().conflicts);
    let told_z = z.settle().conflicts;
    (runs, x.task("a").tags.clone(), told, [z.task("a").tags.clone(), told_z].concat())
}

#[test]
fn a_device_that_slept_through_many_runs_undoes_nothing() {
    let ends: Vec<_> = [10, 14, 15, 16, 17, 20, 40].map(|n| (n, asleep(n))).into_iter().collect();
    assert!(ends.iter().all(|(_, e)| e.1.is_empty() && e.2.is_empty() && e.3.is_empty()), "(starts, (runs named, x shows, x told, z shows and told)) {ends:?}");
}

/// The task has a long past. A copy that an older program wrote (no line) is merged; the user takes away what came
/// with it. The next start must not bring it back.
#[test]
fn a_copy_without_a_line_beside_a_long_past() {
    let mut ends = Vec::new();
    for starts in [2, 20] {
        let (dir, x, _y) = two();
        let mut z = Device::on(&dir, noon());
        for n in 0..starts {
            z = Device::on(&dir, z.clock);
            for part in 0..2 {
                z.edit("a", |t| t.notes = format!("run {n:02} part {part}"));
                z.save();
            }
        }
        let mut old = z.task("a").clone();
        old.add_tag("from the old program");
        z.drive.put(COPY, task_to_json(&old).as_bytes()).unwrap();
        z.settle();
        let there = dump(&dir.0).contains("conflicted");
        z.edit("a", |t| t.tags.clear());
        z.settle();
        let mut again = Device::on(&dir, z.clock);
        let told = again.take_all().conflicts;
        again.settle();
        ends.push((starts, there, again.task("a").tags.clone(), told));
        drop(x);
    }
    assert!(ends.iter().all(|(_, there, tags, _)| !there && tags.is_empty()), "(starts, copy still there, tags after the next start, told) {ends:?}");
}

/// x merged a copy and queued its delete. Before that runs, a program that drops the line writes the task as it had
/// read it before. The delete is refused, rightly; the copy must not go later, unmerged.
#[test]
fn a_copy_kept_from_its_delete_is_merged() {
    let (_dir, mut x, _y) = two();
    let was = lineage::version_of(&x.drive.get(HOME).unwrap());
    let task = x.task("a").clone();
    let mut from_z = task.clone();
    from_z.notes = "a page typed on z".into();
    from_z.touch(noon() + Duration::hours(1));
    x.drive.put(COPY, &lineage::made_from(task_to_json(&from_z).as_bytes(), &was.line)).unwrap();
    x.look();
    // The file with the copy merged in.
    let batch = x.queue.take().unwrap();
    let saved = save(&x.drive, x.files.checked(batch, &x.queue), merge_file);
    end(&mut x, &saved);
    assert!(x.queue.waiting(COPY).is_some(), "the copy is to go");
    let mut old = task;
    old.flagged = true;
    old.touch(noon() + Duration::hours(2));
    x.drive.put(HOME, task_to_json(&old).as_bytes()).unwrap();
    x.save();
    x.settle();
    assert!(on_disk(&x, "a page typed on z"), "the notes are in no file: {:?}", files(&x).keys());
}

/// Two files of one task, one with a long past and one without a line; the user chose a third list.
#[test]
fn the_second_file_goes_and_the_writing_ends() {
    let mut ends = Vec::new();
    for starts in [2, 20] {
        let (dir, _x, _y) = two();
        let mut z = Device::on(&dir, noon());
        z.list("work");
        z.list("third");
        z.save();
        for n in 0..starts {
            z = Device::on(&dir, z.clock);
            for part in 0..2 {
                z.edit("a", |t| t.notes = format!("run {n:02} part {part}"));
                z.save();
            }
        }
        let mut old = z.task("a").clone();
        old.list = "work".into();
        z.clock += Duration::hours(1);
        z.move_to("a", "third");
        z.drive.put(WORK, task_to_json(&old).as_bytes()).unwrap();
        for _ in 0..30 {
            z.look();
            z.save();
        }
        let before = files(&z);
        for _ in 0..5 {
            z.look();
            z.save();
        }
        let after = files(&z);
        let keys: Vec<String> = after.keys().filter(|k| k.contains("a.json")).cloned().collect();
        ends.push((starts, keys, before != after));
        let _dir: TempDir = dir;
    }
    assert!(ends.iter().all(|(_, keys, writes)| keys.len() == 1 && !writes), "(starts, files, still writing) {ends:?}");
}

/// y adds a tag, a step, a day and ticks the task off (v2), x has that and types notes (v3x), y takes it all back
/// (v3y). z saw the first version only, never v2, and finds x's version in place and y's as a copy. Both lines name v2.
#[test]
fn a_common_version_that_nobody_here_saw() {
    let (_dir, mut z, _y) = two();
    let zero = lineage::version_of(&z.drive.get(HOME).unwrap());
    let first = z.task("a").clone();
    let made = |t: &Task, from: &[u8]| lineage::made_from(task_to_json(t).as_bytes(), &lineage::version_of(from).line);
    let mut t = first.clone();
    t.add_tag("wrong");
    t.flagged = true;
    t.due = chrono::NaiveDate::from_ymd_opt(2026, 12, 24);
    t.touch(noon() + Duration::hours(1));
    let v2 = lineage::made_from(task_to_json(&t).as_bytes(), &zero.line);
    let mut x = t.clone();
    x.notes = "typed on x".into();
    x.touch(noon() + Duration::hours(2));
    let mut y = t;
    (y.tags, y.flagged, y.due) = (Vec::new(), false, None);
    y.touch(noon() + Duration::hours(3));
    z.drive.put(HOME, &made(&x, &v2)).unwrap();
    z.drive.put(COPY, &made(&y, &v2)).unwrap();
    let mut told = z.look().conflicts;
    told.extend(z.settle().conflicts);
    let t = z.task("a");
    assert!(
        (t.tags.is_empty() && !t.flagged && t.due.is_none()) || !told.is_empty(),
        "what y took back is there again and nothing is said: tags {:?}, flagged {}, due {:?}; notes {:?}; files {:?}",
        t.tags, t.flagged, t.due, t.notes, files(&z).keys()
    );
}

/// Two devices. x's save meets y's version with a new tag and merges it. y takes the tag away again. The tool keeps
/// x's version in place and y's as a copy; x looks first.
#[test]
fn the_version_a_save_met_is_a_base_later() {
    let (_dir, mut x, _y) = two();
    let zero = lineage::version_of(&x.drive.get(HOME).unwrap());
    let mut t = x.task("a").clone();
    t.add_tag("wrong");
    t.touch(noon() + Duration::minutes(5));
    let v2 = lineage::made_from(task_to_json(&t).as_bytes(), &zero.line);
    x.edit("a", |t| t.notes = "typed on x".into());
    x.drive.put(HOME, &v2).unwrap();
    x.save();
    assert_eq!(x.task("a").tags, ["wrong"]);
    t.tags.clear();
    t.touch(noon() + Duration::minutes(30));
    x.drive.put(COPY, &lineage::made_from(task_to_json(&t).as_bytes(), &lineage::version_of(&v2).line)).unwrap();
    let mut told = x.look().conflicts;
    told.extend(x.settle().conflicts);
    assert!(x.task("a").tags.is_empty() || !told.is_empty(), "the tag y took away is back on x, nothing is said");
}

/// One look finds a version with a tag (merged into an edit that waits), the next one the version made from it
/// without the tag, before the first merge is written (its write failed).
#[test]
fn a_version_that_is_only_merged_in_the_window() {
    let (_dir, mut x, _y) = two();
    let zero = lineage::version_of(&x.drive.get(HOME).unwrap());
    let mut t = x.task("a").clone();
    t.add_tag("wrong");
    t.touch(noon() + Duration::minutes(5));
    let v2 = lineage::made_from(task_to_json(&t).as_bytes(), &zero.line);
    x.edit("a", |t| t.notes = "typed on x".into());
    x.drive.put(HOME, &v2).unwrap();
    x.look();
    t.tags.clear();
    t.touch(noon() + Duration::minutes(30));
    x.drive.put(HOME, &lineage::made_from(task_to_json(&t).as_bytes(), &lineage::version_of(&v2).line)).unwrap();
    let mut told = x.look().conflicts;
    told.extend(x.settle().conflicts);
    assert!(x.task("a").tags.is_empty() || !told.is_empty(), "the tag is back, nothing is said");
}

/// T30 (seed 32172 of wild_05). x moved the task to "work" and saved. It is moved back home, and before that is written
/// (a look is on its way: `pump` waits for it) the look finds y's edited file at home and the one y made of it in "third".
fn turned_up(third: bool, moved_back: bool) -> (String, Vec<String>, String) {
    let (_dir, mut x, _y) = two();
    x.list("work");
    x.list("third");
    x.settle();
    let zero = lineage::version_of(&x.drive.get(HOME).unwrap());
    let mut t = x.task("a").clone();
    t.notes = "a page typed on y".into();
    t.add_tag("of y");
    t.touch(noon() + Duration::minutes(30));
    let edited = lineage::made_from(task_to_json(&t).as_bytes(), &zero.line);
    t.list = "third".into();
    t.touch(noon() + Duration::minutes(31));
    let moved = lineage::made_from(task_to_json(&t).as_bytes(), &lineage::version_of(&edited).line);
    x.move_to("a", "work");
    x.settle();
    if moved_back {
        x.move_to("a", "home");
    }
    x.drive.put(HOME, &edited).unwrap();
    if third {
        x.drive.put("tasks/third/a.json", &moved).unwrap();
    }
    let mut told = x.look().conflicts;
    told.extend(x.settle().conflicts);
    let all = files(&x).into_iter().filter(|(k, _)| k.ends_with("/a.json"));
    let all = all.map(|(k, b)| format!("{k}: {}", String::from_utf8_lossy(&b).split_whitespace().collect::<Vec<_>>().join(" "))).collect();
    (all, told, x.task("a").notes.clone())
}

#[test]
fn two_files_turn_up_while_the_task_is_moved() {
    let (files, told, notes) = turned_up(true, true);
    assert!(files.contains("a page typed on y"), "y's notes are in no file; x shows {notes:?}, told {told:?}: {files}");
}

#[test]
fn control_one_file_turns_up() {
    assert!(turned_up(false, true).0.contains("a page typed on y"));
}

#[test]
fn control_not_moved_back() {
    assert!(turned_up(true, false).0.contains("a page typed on y"));
}

/// x added a tag and takes it back while y's version comes, and what the two make is y's text to the letter. The file
/// has to say that x's edits are in it: x's version with the tag is there as the tool's copy.
#[test]
fn edits_that_make_the_text_that_is_there_are_named() {
    for look_first in [false, true] {
        let (dir, mut x, _y) = two();
        let first = lineage::version_of(&x.drive.get(HOME).unwrap());
        let task = x.task("a").clone();
        x.edit("a", |t| t.tags.push("wrong".into()));
        x.save();
        let from_x = x.drive.get(HOME).unwrap();
        x.edit("a", |t| t.tags.retain(|tag| tag != "wrong"));
        let mut other = task;
        other.flagged = true;
        other.touch(x.clock + Duration::hours(1));
        x.drive.put(HOME, &lineage::made_from(task_to_json(&other).as_bytes(), &first.line)).unwrap();
        if look_first {
            x.look();
        }
        x.save();
        x.drive.put(COPY, &from_x).unwrap();
        let mut z = Device::on(&dir, x.clock);
        z.settle();
        assert!(z.task("a").flagged && z.task("a").tags.is_empty(), "look first {look_first}: {}", dump(&dir.0));
    }
}
