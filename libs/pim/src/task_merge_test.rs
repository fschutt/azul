//! Two versions of one task, list or settings file as one.

use chrono::Datelike;

use super::*;
use crate::{
    repeat::Repeat,
    task::{Attachment, ListColor},
};

fn at(day: u32, hour: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, day).unwrap().and_hms_opt(hour, 0, 0).unwrap()
}

/// The clock of the devices here, after every edit.
fn now() -> DateTime<Utc> {
    at(10, 12).and_utc()
}

fn task() -> Task {
    let mut t = Task::new("t1".into(), "home".into(), "Pay rent".into(), at(1, 8));
    t.due = Some(at(5, 0).date());
    t.subtasks = vec![step("s1", "Check"), step("s2", "Send")];
    t.attachments = vec![file("lease.pdf")];
    t.add_tag("home");
    t
}

fn step(id: &str, title: &str) -> Subtask {
    Subtask { id: id.into(), title: title.into(), done: false }
}

fn file(name: &str) -> Attachment {
    Attachment { name: name.into(), size: 7 }
}

fn edited(base: &Task, day: u32, f: impl FnOnce(&mut Task)) -> Task {
    let mut t = base.clone();
    f(&mut t);
    t.touch(at(day, 12).and_utc());
    t
}

/// The merge from both sides: every device must come to the same task.
fn both(base: Option<&Task>, x: &Task, y: &Task) -> Task {
    let one = merge_tasks(base, x, y, false, now()).0;
    assert_eq!(one, merge_tasks(base, y, x, false, now()).0, "the same on both devices");
    assert_eq!(merge_tasks(Some(&one), &one, &one, false, now()), (one.clone(), 0));
    one
}

#[test]
fn different_fields_changed_on_two_devices_are_both_in() {
    let base = task();
    let x = edited(&base, 2, |t| t.title = "Pay the rent".into());
    let y = edited(&base, 3, |t| {
        t.notes = "from the joint account".into();
        t.priority = Priority::High;
        t.flagged = true;
        t.due_time = NaiveTime::from_hms_opt(9, 0, 0);
    });
    let t = both(Some(&base), &x, &y);
    assert_eq!((t.title.as_str(), t.notes.as_str()), ("Pay the rent", "from the joint account"));
    assert_eq!((t.priority, t.flagged, t.due_time), (Priority::High, true, y.due_time));
    assert_eq!(t.changed, y.changed);
    assert!(t.kept.is_empty());
}

#[test]
fn a_field_both_changed_shows_the_newer_value_and_keeps_the_other() {
    let base = task();
    let x = edited(&base, 2, |t| t.title = "Rent".into());
    let y = edited(&base, 3, |t| t.title = "Rent for January".into());
    let mut t = both(Some(&base), &x, &y);
    assert_eq!(t.title, "Rent for January");
    assert_eq!(t.kept, [Kept { field: TITLE.into(), value: "Rent".into() }]);
    assert!(take_kept(&mut t, 0));
    assert_eq!((t.title.as_str(), t.kept[0].value.as_str()), ("Rent", "Rent for January"));
    assert!(!take_kept(&mut t, 7));
}

/// The same title is typed in Tokyo and half an hour later in Berlin, where the clock on the wall shows the earlier time.
#[test]
fn the_later_change_shows_whatever_the_time_zones_are() {
    let base = task();
    let typed = |title: &str, at: &str| {
        let mut t = base.clone();
        t.title = title.into();
        t.touch(DateTime::parse_from_rfc3339(at).unwrap().to_utc());
        // as the other device reads it
        task_from_json(&task_to_json(&t)).unwrap()
    };
    let tokyo = typed("Rent", "2026-12-08T19:00:00+09:00");
    let berlin = typed("Rent for January", "2026-12-08T11:30:00+01:00");
    let t = both(Some(&base), &tokyo, &berlin);
    assert_eq!(t.title, "Rent for January");
    assert_eq!(t.kept, [Kept { field: TITLE.into(), value: "Rent".into() }]);
}

#[test]
fn a_clock_that_is_wrong_loses_nothing() {
    let base = task();
    // The later edit was made on a device whose clock is a year behind.
    let mut late = edited(&base, 9, |t| t.notes = "the last word".into());
    late.changed = late.changed.map(|at| at - chrono::Duration::days(365));
    let early = edited(&base, 2, |t| t.notes = "first".into());
    let t = both(Some(&base), &late, &early);
    assert_eq!(t.notes, "first");
    assert_eq!(t.kept[0].value, "the last word");
    // A clock that is a little behind changes the merged task again: the stamp does not go back.
    let before = t.changed.expect("both changed it");
    let mut again = t;
    again.touch(before - chrono::Duration::minutes(5));
    assert_eq!(again.changed, Some(before));
}

/// A clock that is a year ahead, or a date somebody chose: it won over every change of the others, for a year.
#[test]
fn a_date_that_is_still_to_come_does_not_win_over_the_changes_of_the_others() {
    let year = chrono::Duration::days(365);
    let mut shown = task();
    for day in 2..6 {
        // both change the title; the one whose clock is a year ahead does it first
        let mut ahead = shown.clone();
        ahead.title = format!("from next year {day}");
        ahead.touch(at(day, 9).and_utc() + year);
        let mine = edited(&shown, day, |t| t.title = format!("Pay the rent {day}"));
        assert_eq!(mine.changed, Some(at(day, 12).and_utc()), "a change has the date of its own clock, whatever the task had before");
        assert_eq!(both(Some(&shown), &shown, &mine), mine, "a device that still has the date of next year does not bring it back");
        let t = both(Some(&shown), &mine, &ahead);
        assert_eq!(t.title, mine.title);
        assert_eq!(t.kept.last(), Some(&Kept { field: TITLE.into(), value: ahead.title.clone() }), "nothing is lost");
        // the same in a save
        let json = |t: &Task| task_to_json(t).into_bytes();
        let saved = merge_file_at(&t.key(), Some(&json(&shown)), &json(&ahead), &json(&mine), now());
        assert_eq!(saved, Merged::One(json(&t)));
        shown = t;
    }
    // two of them: the later one, as before
    let mut x = edited(&shown, 6, |t| t.notes = "x".into());
    let mut y = edited(&shown, 6, |t| t.notes = "y".into());
    (x.changed, y.changed) = (Some(at(6, 9).and_utc() + year), Some(at(6, 10).and_utc() + year));
    assert_eq!(both(Some(&shown), &x, &y).notes, "y");
    // two honest clocks are five minutes apart, and not ten
    x.changed = Some(now());
    for (minutes, shows) in [(5, "y"), (10, "x")] {
        y.changed = Some(now() + chrono::Duration::minutes(minutes));
        assert_eq!(both(Some(&shown), &x, &y).notes, shows, "{minutes} minutes ahead");
    }
}

#[test]
fn a_step_that_two_devices_with_other_clocks_put_beside_the_other_is_there_once() {
    let base = task();
    let x = edited(&base, 2, |t| t.subtasks.extend([step("s3", "Tell Ann"), step("s3-2", "File the receipt")]));
    let y = edited(&base, 3, |t| t.subtasks.extend([step("s3", "File the receipt"), step("s3-2", "Tell Ann")]));
    let titles: Vec<String> = both(Some(&base), &x, &y).subtasks.into_iter().map(|s| s.title).collect();
    assert_eq!(titles, ["Check", "Send", "File the receipt", "Tell Ann"]);
}

#[test]
fn what_is_being_typed_shows_even_when_the_other_side_is_newer() {
    let base = task();
    let mine = edited(&base, 2, |t| t.notes = "typing th".into());
    let theirs = edited(&base, 9, |t| t.notes = "from the phone".into());
    let (t, kept) = merge_tasks(Some(&base), &mine, &theirs, true, now());
    assert_eq!((t.notes.as_str(), kept), ("typing th", 1));
    assert_eq!(t.kept[0].value, "from the phone");
}

#[test]
fn steps_tags_and_files_of_both_sides_are_in() {
    let base = task();
    let x = edited(&base, 2, |t| {
        t.subtasks[0].done = true;
        t.subtasks.push(step("s3", "Tell Ann"));
        t.add_tag("money");
        t.attachments.push(file("bill.pdf"));
    });
    let y = edited(&base, 3, |t| {
        t.subtasks[0].title = "Check the amount".into();
        t.subtasks.push(step("s3", "File the receipt"));
        t.remove_tag("home");
        t.attachments.push(file("photo.jpg"));
    });
    let t = both(Some(&base), &x, &y);
    let titles: Vec<&str> = t.subtasks.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["Check the amount", "Send", "File the receipt", "Tell Ann"]);
    assert!(t.subtasks[0].done);
    let ids: std::collections::BTreeSet<&str> = t.subtasks.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids.len(), 4, "each step has an id of its own");
    assert_eq!(t.tags, ["money"]);
    let files: Vec<&str> = t.attachments.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(files.len(), 3, "{files:?}");
}

#[test]
fn a_day_taken_away_and_a_time_set_on_it_keep_the_day() {
    let base = task();
    let x = edited(&base, 9, |t| t.due = None);
    let y = edited(&base, 3, |t| t.due_time = NaiveTime::from_hms_opt(9, 0, 0));
    let t = both(Some(&base), &x, &y);
    assert_eq!((t.due.map(|d| d.day()), t.due_time), (Some(5), y.due_time));
}

#[test]
fn a_repeating_task_completed_twice_leaves_one_next_occurrence() {
    let mut base = task();
    base.repeat = Some(Repeat::daily());
    let (mut x, mut y) = (base.clone(), base.clone());
    let nx = x.complete(x.next_id(), at(5, 9), at(5, 9).and_utc()).expect("the next");
    let ny = y.complete(y.next_id(), at(5, 11), at(5, 11).and_utc()).expect("the next");
    assert_eq!(nx.id, ny.id);
    assert!(task::is_id(&nx.id) && nx.id != base.id);
    assert_ne!(nx.next_id(), nx.id);
    let t = both(Some(&base), &x, &y);
    assert_eq!((t.completed, t.repeat.as_ref()), (Some(at(5, 9)), None));
    assert!(both(None, &nx, &ny).kept.is_empty());
}

#[test]
fn a_task_completed_here_while_its_rule_was_changed_there_keeps_the_rule_for_the_user() {
    let mut base = task();
    base.repeat = Some(Repeat::daily());
    let mut x = base.clone();
    x.complete(x.next_id(), at(5, 9), at(5, 9).and_utc());
    let y = edited(&base, 9, |t| t.repeat = Some(Repeat::weekly()));
    let mut t = both(Some(&base), &x, &y);
    assert!(t.is_done() && t.repeat.is_none());
    assert_eq!(t.kept.len(), 1);
    assert!(take_kept(&mut t, 0));
    assert_eq!(t.repeat, Some(Repeat::weekly()));
}

#[test]
fn without_a_base_nothing_that_is_filled_goes() {
    let mut x = task();
    x.notes = "x".into();
    let mut y = task();
    y.completed = Some(at(4, 1));
    y.attachments = vec![file("other.pdf")];
    let t = both(None, &x, &y);
    assert!(t.is_done());
    assert_eq!((t.notes.as_str(), t.attachments.len()), ("x", 2));
}

#[test]
fn every_kept_value_reads_back() {
    let mut t = task();
    t.due_time = NaiveTime::from_hms_opt(9, 30, 0);
    t.repeat = Some(Repeat::monthly().on_month_day(5));
    t.reminder = Some(Reminder::Before(15));
    t.priority = Priority::Low;
    for name in [TITLE, NOTES, DUE, REPEAT, REMINDER, PRIORITY, LIST] {
        let mut other = Task::new("t1".into(), "work".into(), "x".into(), at(1, 1));
        assert!(set_value(&mut other, name, &value_of(&t, name).unwrap()), "{name}");
        assert_eq!(value_of(&other, name), value_of(&t, name));
    }
    let before = t.clone();
    for (name, value) in [(DUE, "soon"), (REMINDER, "at noon"), (PRIORITY, "x"), (REPEAT, "{}"), (LIST, "../x"), ("new", "1")] {
        assert!(!set_value(&mut t, name, value), "{name}");
    }
    assert_eq!(t, before);
    let json = task_to_json(&Task { kept: vec![Kept { field: "new".into(), value: "1".into() }], ..t });
    assert_eq!(task_from_json(&json).unwrap().kept.len(), 1, "a field of a newer app is not dropped");
}

#[test]
fn a_list_renamed_on_both_sides_keeps_both_names() {
    let base = TaskList::new("home".into(), "Home".into(), 1);
    let (mut x, mut y) = (base.clone(), base.clone());
    x.name = "House".into();
    y.name = "Flat".into();
    y.color = ListColor::Red;
    let l = merge_lists(Some(&base), &x, &y);
    assert_eq!((l.name.as_str(), l.color), ("House", ListColor::Red));
    assert_eq!(l.kept, [Kept { field: NAME.into(), value: "Flat".into() }]);
    assert_eq!(list_from_json(&list_to_json(&l)).unwrap(), l);
}

#[test]
fn a_file_that_does_not_read_is_never_written_over_at_once() {
    let mine = task_to_json(&task()).into_bytes();
    let key = task().key();
    assert_eq!(merge_file(&key, None, &mine, &mine[..mine.len() / 2]), Merged::Unreadable);
    assert_eq!(merge_file(&key, None, &mine, b""), Merged::Unreadable);
    let newer = String::from_utf8(mine.clone()).unwrap().replace("\"version\": 1", "\"version\": 9");
    assert!(matches!(merge_file(&key, None, &mine, newer.as_bytes()), Merged::Refused(_)));
}
