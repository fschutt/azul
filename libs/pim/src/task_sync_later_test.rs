//! Tasks, lists and settings: the cases of the second and third look of 22 December.

use azul_storage::Drive;
use chrono::{Duration, NaiveDate};

use super::{
    task_sync_past_test::files,
    task_sync_test::{noon, two, Device},
    *,
};
use crate::{
    lineage::{self, Line},
    shared_files::{rough::Rough, save},
    task_merge::merge_file,
};

const HOME: &str = "tasks/home/a.json";
const WORK: &str = "tasks/work/a.json";
const THIRD: &str = "tasks/third/a.json";

fn line(bytes: &[u8]) -> Line {
    lineage::version_of(bytes).line
}

fn file(t: &Task, from: &Line) -> Vec<u8> {
    lineage::made_from(task_to_json(t).as_bytes(), from)
}

/// As AzTasks does it: after a look what is queued is saved at once, until nothing waits.
fn prompt(d: &mut Device) -> Vec<String> {
    let mut told = d.look().conflicts;
    for _ in 0..4 {
        told.extend(d.save().conflicts);
    }
    told
}

fn tasks_of(d: &Device) -> Vec<String> {
    files(d).into_keys().filter(|k| k.ends_with("/a.json")).collect()
}

/// x only looks. y moved the task work -> home (the tool takes the old file away first), days later y sets a day,
/// takes it back and moves the task to "third", and again the old file goes first. The base is the file it had last.
#[test]
fn a_task_moved_twice_elsewhere_is_merged_against_its_last_file() {
    let (_dir, mut x, _y) = two();
    x.list("work");
    x.list("third");
    x.move_to("a", "work");
    x.settle();
    let v2 = x.drive.get(WORK).unwrap();
    // y: work -> home.
    let mut t = x.task("a").clone();
    t.list = "home".into();
    t.touch(noon() + Duration::days(1));
    let v3 = file(&t, &line(&v2));
    x.drive.delete(WORK).unwrap();
    prompt(&mut x);
    x.drive.put(HOME, &v3).unwrap();
    let mut told = prompt(&mut x);
    // y: a day.
    t.due = NaiveDate::from_ymd_opt(2026, 12, 24);
    t.touch(noon() + Duration::days(2));
    let v5 = file(&t, &line(&v3));
    x.drive.put(HOME, &v5).unwrap();
    told.extend(prompt(&mut x));
    assert_eq!((x.task("a").list.as_str(), x.task("a").due, told.len()), ("home", t.due, 0));
    // y: no day, and to "third".
    t.due = None;
    t.list = "third".into();
    t.touch(noon() + Duration::days(3));
    let v6 = file(&t, &line(&v5));
    x.drive.delete(HOME).unwrap();
    prompt(&mut x);
    x.drive.put(THIRD, &v6).unwrap();
    let told = prompt(&mut x);
    let shown = x.task("a");
    assert!(shown.due.is_none(), "the day y took away is back: {:?} in {}, kept {:?}, told {told:?}", shown.due, shown.list, shown.kept);
    assert!(shown.kept.is_empty() && told.is_empty(), "nobody typed on x: kept {:?}, told {told:?}", shown.kept);
}

/// One look finds two files of a task: y's edited file in the old list (a tag), and the file of the task as y wrote it
/// after that, without the tag. (The delete of the first has not come through.)
fn both_in_one_look(first: bool) -> (Vec<String>, Vec<String>, Vec<String>) {
    let (_dir, mut x, _y) = two();
    x.list("work");
    x.settle();
    let v1 = x.drive.get(HOME).unwrap();
    let mut t = x.task("a").clone();
    x.move_to("a", "work");
    x.settle();
    let v2 = x.drive.get(WORK).unwrap();
    assert_eq!(tasks_of(&x), [WORK]);
    // y, which had not seen the move, adds a tag; then it sees the move, keeps "work", and the user takes the tag away.
    t.add_tag("wrong");
    t.touch(noon() + Duration::hours(1));
    let edited = file(&t, &line(&v1));
    let mut late = x.task("a").clone();
    late.touch(noon() + Duration::hours(2));
    let last = file(&late, &line(&v2).join(&line(&edited)));
    let mut told = Vec::new();
    x.drive.put(HOME, &edited).unwrap();
    if !first {
        told.extend(prompt(&mut x));
    }
    x.drive.put(WORK, &last).unwrap();
    told.extend(prompt(&mut x));
    told.extend(x.settle().conflicts);
    (x.task("a").tags.clone(), told, tasks_of(&x))
}

#[test]
fn two_files_in_one_look_the_later_took_a_tag_away() {
    let (tags, told, files) = both_in_one_look(true);
    assert!(tags.is_empty() || !told.is_empty(), "the tag y took away is back, nothing is said: {tags:?}, files {files:?}");
}

/// x sleeps, y clears the task, uses it in many runs, and moves it to another list. Nobody typed on x.
fn moved_while_asleep(starts: usize, moved: bool) -> (Vec<String>, Vec<String>) {
    let (dir, mut x, mut y) = two();
    y.list("work");
    y.edit("a", |t| {
        t.add_tag("urgent");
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
    if moved {
        z.move_to("a", "work");
        z.settle();
    }
    let mut told = prompt(&mut x);
    told.extend(x.settle().conflicts);
    (x.task("a").tags.clone(), told)
}

#[test]
fn a_task_that_moved_while_a_device_slept_long() {
    let ends = [(4, true), (20, false), (20, true)].map(|(n, moved)| ((n, moved), moved_while_asleep(n, moved)));
    // With a line that was cut, in another list, nobody can tell: it is said.
    assert!(ends.iter().all(|(_, (tags, told))| tags.is_empty() || !told.is_empty()), "((starts, moved), (tags, told)) {ends:?}");
}

/// The user moves the task on x while a look is on its way, which finds that the old file is gone for good (y moved
/// the task too, and the delete came first). The new file has to name the old one.
#[test]
fn moved_while_the_old_file_goes() {
    let (_dir, mut x, _y) = two();
    x.list("work");
    x.settle();
    let was = lineage::version_of(&x.drive.get(HOME).unwrap());
    x.drive.delete(HOME).unwrap();
    x.look();
    x.move_to("a", "work");
    x.look();
    x.settle();
    let now = lineage::version_of(&x.drive.get(WORK).unwrap());
    assert!(was.is_held_by(&now), "work/a.json does not name the file it was made from");
}

// ==== Lists ====

const LIST: &str = "tasks/home/list.json";

fn list_file(l: &TaskList, from: &Line) -> Vec<u8> {
    lineage::made_from(list_to_json(l).as_bytes(), from)
}

/// y renames a list and gives it a group, x (from that) another place, y takes name and group back. z never saw the
/// middle one, and finds x's version and y's as a copy. As with tasks: the wrong value may show, but it is told.
#[test]
fn a_list_renamed_and_named_back() {
    let (_dir, mut z, _y) = two();
    z.look();
    let zero = line(&z.drive.get(LIST).unwrap());
    let first = z.lists[0].clone();
    let mut l = first.clone();
    (l.name, l.group) = ("Wrong name".into(), "Wrong group".into());
    let middle = list_file(&l, &zero);
    let mut from_x = l.clone();
    from_x.order += 5;
    z.drive.put(LIST, &list_file(&from_x, &line(&middle))).unwrap();
    z.drive.put("tasks/home/list (y's conflicted copy).json", &list_file(&first, &line(&middle))).unwrap();
    let mut told = z.look().lists;
    for _ in 0..4 {
        told.extend(z.save().lists);
        told.extend(z.look().lists);
    }
    let l = &z.lists[0];
    assert!(
        (l.name == first.name && l.group == first.group) || !told.is_empty() || !l.kept.is_empty(),
        "the name and the group y took back are there again, nothing is said: {l:?}, files {:?}",
        files(&z).keys()
    );
}

/// AzTasks starts and finds a copy of a list whose group was taken away.
#[test]
fn a_copy_of_a_list_met_at_the_start() {
    let (dir, mut x, _y) = two();
    x.look();
    let mut l = x.lists[0].clone();
    l.group = "Old group".into();
    let was = list_file(&l, &line(&x.drive.get(LIST).unwrap()));
    x.drive.put(LIST, &was).unwrap();
    let mut from_x = l.clone();
    from_x.order += 5;
    x.drive.put(LIST, &list_file(&from_x, &line(&was))).unwrap();
    l.group.clear();
    x.drive.put("tasks/home/list (y's conflicted copy).json", &list_file(&l, &line(&was))).unwrap();
    let mut z = Device::on(&dir, noon());
    let mut told = z.take_all().lists;
    for _ in 0..4 {
        told.extend(z.save().lists);
        told.extend(z.look().lists);
    }
    let l = &z.lists[0];
    assert!(l.group.is_empty() || !told.is_empty() || !l.kept.is_empty(), "the group is back, the copy is gone, nothing is said: {l:?}, {:?}", files(&z).keys());
}

// ==== A program without a line, and a window that forgot ====

/// x types a page into the task and moves it to "work". y, with a program that writes no line, ticks the flag in the
/// file at home, as it had read it before: the edit beats the delete, and the file at home is back.
fn edited_in_the_old_place(with_line: bool) -> (String, String, Vec<String>, bool, Vec<String>) {
    let (_dir, mut x, _y) = two();
    x.list("work");
    x.settle();
    let v1 = x.drive.get(HOME).unwrap();
    let mut from_y = x.task("a").clone();
    x.edit("a", |t| t.notes = "a page typed on x".into());
    x.move_to("a", "work");
    x.settle();
    from_y.flagged = true;
    from_y.touch(noon() + Duration::hours(2));
    let bytes = if with_line { file(&from_y, &line(&v1)) } else { task_to_json(&from_y).into_bytes() };
    x.drive.put(HOME, &bytes).unwrap();
    let mut told = prompt(&mut x);
    told.extend(x.settle().conflicts);
    let there = files(&x).values().any(|b| String::from_utf8_lossy(b).contains("a page typed on x"));
    let t = x.task("a");
    (t.notes.clone(), t.list.clone(), told, there, tasks_of(&x))
}

#[test]
fn a_program_without_a_line_writes_into_the_old_file() {
    let end = edited_in_the_old_place(false);
    assert!(end.3, "the page is in no file (notes, list, told, there, files): {end:?}");
}

#[test]
fn control_a_program_with_a_line() {
    let end = edited_in_the_old_place(true);
    assert!(end.3 && end.0 == "a page typed on x", "{end:?}");
}

/// As `a_copy_named_by_a_window_that_forgot_it`, but y's version is found by a look before the delete is written (the
/// user deletes while the look is on its way).
#[test]
fn a_window_that_forgot_a_copy_by_a_look() {
    let (dir, mut x, _y) = two();
    let was = lineage::version_of(&x.drive.get(HOME).unwrap());
    let task = x.task("a").clone();
    let mut from_z = task.clone();
    from_z.notes = "a page typed on z".into();
    from_z.touch(noon() + Duration::hours(1));
    let mut from_y = task;
    from_y.flagged = true;
    from_y.touch(noon() + Duration::hours(2));
    x.drive.put("tasks/home/a (z's conflicted copy).json", &file(&from_z, &was.line)).unwrap();
    x.look();
    let rough = Rough::new(azul_storage::LocalDrive::new(&dir.0), 1);
    rough.state.lock().unwrap().stuck.push(HOME.into());
    x.queue.retry();
    let batch = x.queue.take().unwrap();
    let saved = save(&rough, x.files.checked(batch, &x.queue), merge_file);
    x.queue.finish(saved.failed.clone());
    x.take(|files, book, now| files.take_saved(book, &saved, now));
    x.delete("a");
    x.drive.put(HOME, &file(&from_y, &was.line)).unwrap();
    assert_eq!(x.look().arrived, ["a"]);
    let shown = x.task("a").notes.clone();
    x.edit("a", |t| {
        t.add_tag("later");
    });
    x.settle();
    let there = files(&x).values().any(|b| String::from_utf8_lossy(b).contains("a page typed on z"));
    assert!(there, "the notes of z are in no file; shown after the return {shown:?}: {:?}", files(&x).keys());
}

/// The other way round: a program without a line wrote a page into the file at home, x has read it. y, which never saw
/// that, moves the task to "work" (with a line). Two files, so no tool makes a copy.
#[test]
fn a_page_of_a_program_without_a_line_beside_a_move() {
    let (_dir, mut x, _y) = two();
    x.list("work");
    x.settle();
    let v1 = x.drive.get(HOME).unwrap();
    let mut page = x.task("a").clone();
    let mut from_y = page.clone();
    page.notes = "a page typed in the old program".into();
    page.touch(noon() + Duration::hours(1));
    x.drive.put(HOME, task_to_json(&page).as_bytes()).unwrap();
    prompt(&mut x);
    assert_eq!(x.task("a").notes, page.notes);
    from_y.list = "work".into();
    from_y.touch(noon() + Duration::hours(2));
    x.drive.put(WORK, &file(&from_y, &line(&v1))).unwrap();
    let mut told = prompt(&mut x);
    told.extend(x.settle().conflicts);
    let there = files(&x).values().any(|b| String::from_utf8_lossy(b).contains("a page typed in the old program"));
    assert!(there, "the page is in no file: x shows {:?}, told {told:?}, files {:?}", x.task("a").notes, tasks_of(&x));
}

/// x has typed a page and saved it. The tool puts another version in its place,
/// which does not say what became of x's (its line was cut, or it has none), and keeps x's as a copy. Before a look the
/// user adds a tag, and the save meets that version. The copy has to be merged when it is read.
fn save_meets_a_later_version(cut: bool, look_first: bool) -> (String, Vec<String>, Vec<String>) {
    let (_dir, mut x, _y) = two();
    let v1 = x.drive.get(HOME).unwrap();
    let mut theirs = x.task("a").clone();
    x.edit("a", |t| t.notes = "a page typed on x".into());
    x.settle();
    let own = x.drive.get(HOME).unwrap();
    let mut there = v1;
    theirs.flagged = true;
    for n in 0..40 {
        theirs.touch(noon() + Duration::hours(1) + Duration::minutes(n));
        there = if cut { file(&theirs, &line(&there)) } else { task_to_json(&theirs).into_bytes() };
    }
    x.drive.put(HOME, &there).unwrap();
    x.drive.put("tasks/home/a (x's conflicted copy).json", &own).unwrap();
    let mut told = if look_first { prompt(&mut x) } else { Vec::new() };
    x.edit("a", |t| {
        t.add_tag("later");
    });
    for _ in 0..3 {
        told.extend(x.save().conflicts);
    }
    told.extend(x.settle().conflicts);
    let has = |b: &Vec<u8>| String::from_utf8_lossy(b).contains("a page typed on x");
    (x.task("a").notes.clone(), told, files(&x).iter().filter(|(_, b)| has(b)).map(|(k, _)| k.clone()).collect())
}

#[test]
fn a_save_that_meets_a_cut_line() {
    let end = save_meets_a_later_version(true, false);
    assert!(!end.2.is_empty(), "the page is in no file (notes, told, files with it): {end:?}");
}

#[test]
fn a_save_that_meets_a_version_without_a_line() {
    let end = save_meets_a_later_version(false, false);
    assert!(!end.2.is_empty(), "the page is in no file (notes, told, files with it): {end:?}");
}

#[test]
fn control_a_look_before() {
    for cut in [false, true] {
        let end = save_meets_a_later_version(cut, true);
        assert!(!end.2.is_empty(), "cut {cut}: {end:?}");
    }
}

/// As the one before with a line that was cut, as the seed has it: x started again since it typed the page. The other version was
/// made from the same one a moment before; its line is long, but it reaches back far beyond x's version, and would name it.
#[test]
fn a_save_after_a_start_that_meets_a_cut_line() {
    let (dir, x, _y) = two();
    let mut t = x.task("a").clone();
    let mut there = x.drive.get(HOME).unwrap();
    for n in 0..40 {
        t.touch(noon() + Duration::minutes(n));
        there = file(&t, &line(&there));
    }
    x.drive.put(HOME, &there).unwrap();
    let mut x = Device::on(&dir, noon() + Duration::hours(1));
    x.edit("a", |t| t.notes = "a page typed on x".into());
    x.settle();
    let own = x.drive.get(HOME).unwrap();
    let mut x = Device::on(&dir, noon() + Duration::hours(2));
    t.flagged = true;
    for n in 0..5 {
        t.touch(noon() + Duration::hours(3) + Duration::minutes(n));
        there = file(&t, &line(&there));
    }
    assert!(!lineage::version_of(&own).is_held_by(&lineage::version_of(&there)));
    x.drive.put(HOME, &there).unwrap();
    x.drive.put("tasks/home/a (x's conflicted copy).json", &own).unwrap();
    x.edit("a", |t| {
        t.add_tag("later");
    });
    let mut told = Vec::new();
    for _ in 0..3 {
        told.extend(x.save().conflicts);
    }
    told.extend(x.settle().conflicts);
    let there = files(&x).values().any(|b| String::from_utf8_lossy(b).contains("a page typed on x"));
    assert!(there, "the page is in no file: x shows {:?}, told {told:?}, files {:?}", x.task("a").notes, tasks_of(&x));
}

// ==== Files that are gone, and lines that are too short ====

const COPY: &str = "tasks/home/a (conflicted copy).json";

fn on_disk(d: &Device, words: &str) -> bool {
    files(d).values().any(|b| String::from_utf8_lossy(b).contains(words))
}

/// Days ago y moved the task home -> work (the tool took the old file away first). It got a day since. Now the user of x
/// moves it back home while a look is on its way, and that look finds that y had moved it to "third" (old file first again)
/// and taken the day away. The shown key has a former file, of days ago.
fn moved_back_to_a_former_place(user_moves: bool) -> (Option<NaiveDate>, String, Vec<String>, Vec<crate::task::Kept>) {
    let (_dir, mut x, _y) = two();
    x.list("work");
    x.list("third");
    x.settle();
    let v1 = x.drive.get(HOME).unwrap();
    let mut t = x.task("a").clone();
    t.list = "work".into();
    t.touch(noon() + Duration::hours(1));
    let v2 = file(&t, &line(&v1));
    x.drive.delete(HOME).unwrap();
    prompt(&mut x);
    x.drive.put(WORK, &v2).unwrap();
    prompt(&mut x);
    t.due = NaiveDate::from_ymd_opt(2026, 12, 24);
    t.touch(noon() + Duration::hours(2));
    let v3 = file(&t, &line(&v2));
    x.drive.put(WORK, &v3).unwrap();
    prompt(&mut x);
    assert_eq!((x.task("a").list.as_str(), x.task("a").due), ("work", t.due));
    t.due = None;
    t.list = "third".into();
    t.touch(noon() + Duration::hours(3));
    let v4 = file(&t, &line(&v3));
    x.drive.delete(WORK).unwrap();
    prompt(&mut x);
    if user_moves {
        x.move_to("a", "home");
    }
    x.drive.put(THIRD, &v4).unwrap();
    let mut told = prompt(&mut x);
    told.extend(x.settle().conflicts);
    let t = x.task("a");
    (t.due, t.list.clone(), told, t.kept.clone())
}

#[test]
fn moved_by_hand_to_a_place_it_had_before() {
    let end = moved_back_to_a_former_place(true);
    assert!(end.0.is_none(), "the day y took away is back (day, list, told, kept): {end:?}");
}

#[test]
fn a_task_moved_twice_elsewhere_control() {
    let end = moved_back_to_a_former_place(false);
    assert!(end.0.is_none(), "{end:?}");
}

/// x deletes the task (its file holds a page of z). y, which had not seen the page, edited and moved the task: it is
/// back in "work". x moves it home. z has the task with its page and an edit since. The page stays on z.
#[test]
fn a_task_that_came_back_does_not_name_what_was_deleted() {
    let (_dir, mut x, _y) = two();
    x.list("work");
    x.settle();
    let v1 = x.drive.get(HOME).unwrap();
    let mut page = x.task("a").clone();
    let mut from_y = page.clone();
    page.notes = "a page typed on z".into();
    page.touch(noon() + Duration::hours(1));
    let v2 = file(&page, &line(&v1));
    x.drive.put(HOME, &v2).unwrap();
    prompt(&mut x);
    x.delete("a");
    x.save();
    from_y.list = "work".into();
    from_y.flagged = true;
    from_y.touch(noon() + Duration::hours(2));
    x.drive.put(WORK, &file(&from_y, &line(&v1))).unwrap();
    prompt(&mut x);
    x.move_to("a", "home");
    x.save();
    let now = lineage::version_of(&x.drive.get(HOME).unwrap());
    assert!(!lineage::version_of(&v2).is_held_by(&now), "home/a.json says that it holds the page; its notes are {:?}", x.task("a").notes);
}

/// The task has a file in two lists, and the one at home holds x's page. The merged file in "work" is written; before the
/// one at home goes, a program without lines writes over the first, without the page. The one at home is merged again.
#[test]
fn another_file_is_not_in_the_version_that_took_the_place() {
    let (_dir, mut x, _y) = two();
    x.list("work");
    x.settle();
    let v1 = x.drive.get(HOME).unwrap();
    let mut other = x.task("a").clone();
    other.list = "work".into();
    other.touch(noon() + Duration::hours(1));
    x.edit("a", |t| t.notes = "a page typed on x".into());
    x.settle();
    x.drive.put(WORK, &file(&other, &line(&v1))).unwrap();
    x.look();
    let batch = x.queue.take().unwrap();
    let (puts, deletes): (Vec<Write>, Vec<Write>) = batch.into_iter().partition(|w| matches!(w, Write::Put { .. }));
    assert_eq!(x.task("a").list, "work");
    let saved = save(&x.drive, x.files.checked(puts, &x.queue), merge_file);
    x.queue.finish(Vec::new());
    x.take(|files, book, now| files.take_saved(book, &saved, now));
    for write in deletes {
        x.queue.delete(write.key().to_string());
    }
    other.flagged = true;
    other.touch(noon() + Duration::hours(3));
    x.drive.put(WORK, task_to_json(&other).as_bytes()).unwrap();
    let mut told = prompt(&mut x);
    told.extend(x.settle().conflicts);
    assert!(on_disk(&x, "a page typed on x"), "the page is in no file; told {told:?}, {:?}", files(&x).keys());
}

/// Two lines longer than 32 runs: x's copy cannot be named. The window closes after the file is written and before the copy
/// goes. The next start may bring a value back, but it says so, and loses nothing.
#[test]
fn a_copy_that_cannot_be_named_and_a_start() {
    let (dir, x, _y) = two();
    let mut t = x.task("a").clone();
    t.add_tag("wrong");
    let first = file(&t, &line(&x.drive.get(HOME).unwrap()));
    let mut there = first.clone();
    for n in 0..40 {
        t.touch(noon() + Duration::minutes(n));
        there = file(&t, &line(&there));
    }
    let mut from_z = t.clone();
    from_z.notes = "a page typed on z".into();
    from_z.touch(noon() + Duration::minutes(1));
    x.drive.put(HOME, &there).unwrap();
    x.drive.put(COPY, &file(&from_z, &line(&first))).unwrap();
    let mut x = Device::on(&dir, noon() + Duration::hours(1));
    assert_eq!(x.task("a").notes, "a page typed on z");
    // Only the file is written.
    let batch = x.queue.take().unwrap();
    let saved = save(&x.drive, x.files.checked(batch, &x.queue), merge_file);
    x.queue.finish(saved.failed.clone());
    x.take(|files, book, now| files.take_saved(book, &saved, now));
    // The user takes the tag and the page away, and that is saved, alone.
    x.edit("a", |t| {
        t.tags.clear();
        t.notes = "written over".into();
    });
    let batch: Vec<Write> = x.queue.take().unwrap().into_iter().filter(|w| matches!(w, Write::Put { .. })).collect();
    let _saved = save(&x.drive, x.files.checked(batch, &x.queue), merge_file);
    let mut again = Device::on(&dir, noon() + Duration::hours(2));
    let mut told = again.take_all().conflicts;
    told.extend(again.settle().conflicts);
    let t = again.task("a");
    let is_as_left = t.tags.is_empty() && t.notes == "written over";
    assert!(is_as_left || !told.is_empty(), "{t:?}");
    assert!(on_disk(&again, "written over"), "what was typed last is in no file: {t:?}");
}

/// What the one before would do to z, who typed the page, has it on its disk with a tag added since, and deleted nothing.
#[test]
fn the_page_stays_on_the_device_that_typed_it() {
    let (_dir, mut x, _y) = two();
    x.list("work");
    x.settle();
    let v1 = x.drive.get(HOME).unwrap();
    let old = x.task("a").clone();
    // z has a folder of its own.
    let (_dir_z, mut z, _z2) = two();
    z.list("work");
    z.settle();
    z.drive.put(HOME, &v1).unwrap();
    prompt(&mut z);
    z.edit("a", |t| t.notes = "a page typed on z".into());
    z.settle();
    let page = z.drive.get(HOME).unwrap();
    // The page comes to x, whose user deletes the task. y had edited and moved it, without having seen the page.
    x.drive.put(HOME, &page).unwrap();
    prompt(&mut x);
    assert_eq!(x.task("a").notes, "a page typed on z");
    x.delete("a");
    x.save();
    let mut from_y = old;
    from_y.list = "work".into();
    from_y.flagged = true;
    from_y.touch(noon() + Duration::hours(2));
    x.drive.put(WORK, &file(&from_y, &line(&v1))).unwrap();
    prompt(&mut x);
    x.clock = noon() + Duration::hours(3);
    x.move_to("a", "home");
    x.save();
    let from_x = x.drive.get(HOME).unwrap();
    // z adds a tag meanwhile; the tool puts x's file in place and z's beside it.
    z.edit("a", |t| {
        t.add_tag("of z");
    });
    z.settle();
    let own = z.drive.get(HOME).unwrap();
    z.drive.put(HOME, &from_x).unwrap();
    z.drive.put(COPY, &own).unwrap();
    let mut told = prompt(&mut z);
    told.extend(z.settle().conflicts);
    let t = z.task("a");
    assert!(
        t.notes == "a page typed on z" || !told.is_empty(),
        "z's page is gone from z, nothing is said: tags {:?}, notes {:?}, kept {:?}, files {:?}",
        t.tags, t.notes, t.kept, files(&z).keys()
    );
}
