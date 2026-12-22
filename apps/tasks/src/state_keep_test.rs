//! What must not be lost: notes being typed, a snoozed repeating task's reminder, a task added early.

use std::sync::Arc;

use azul_pim::testing::TempDir;
use azul_storage::LocalDrive;

use super::*;
use crate::{model::Reminder, recur::Repeat};

fn day(d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 10, d).expect("a day")
}

fn at(d: u32, h: u32, m: u32) -> NaiveDateTime {
    day(d).and_hms_opt(h, m, 0).expect("a time")
}

/// A state with one task, due on the 5th at 9:00, that reminds 15 minutes before.
fn state() -> (Tasks, TempDir) {
    let dir = TempDir::create();
    let mut s = Tasks::new(Arc::new(LocalDrive::new(&dir.0)), dir.0.clone(), View::Smart(Smart::All));
    let list = s.new_list("Home", "");
    let mut t = Task::new("t1".into(), list, "Water".into(), at(1, 8, 0));
    t.due = Some(day(5));
    t.due_time = chrono::NaiveTime::from_hms_opt(9, 0, 0);
    t.reminder = Some(Reminder::Before(15));
    t.repeat = Some(Repeat::daily());
    s.tasks.push(t);
    (s, dir)
}

#[test]
fn a_snoozed_repeating_task_reminds_next_time_as_it_was_set() {
    let (mut s, _dir) = state();
    s.banners.push("t1".to_string());
    s.snooze("t1", at(5, 8, 45));
    assert_eq!(s.tasks[0].reminder, Some(Reminder::At(at(5, 8, 55))));
    assert!(s.banners.is_empty());
    s.snooze("t1", at(5, 8, 55));
    assert_eq!(s.tasks[0].reminder, Some(Reminder::At(at(5, 9, 5))), "snoozed twice");
    let next = s.toggle_done(0, at(5, 9, 10)).expect("the next occurrence");
    assert_eq!(s.tasks[next].reminder, Some(Reminder::Before(15)));
}

#[test]
fn a_next_occurrence_that_is_there_already_is_not_added_twice() {
    let (mut s, _dir) = state();
    let mut next = s.tasks[0].clone();
    next.id = s.tasks[0].next_id();
    next.notes = "made on the other device".into();
    s.tasks.push(next.clone());
    assert_eq!(s.toggle_done(0, at(5, 9, 10)), None);
    assert!(s.tasks[0].is_done());
    assert_eq!(s.tasks.len(), 2);
    assert_eq!(s.tasks[1], next);
}

#[test]
fn a_tag_typed_without_enter_is_kept_when_the_selection_changes() {
    let (mut s, _dir) = state();
    s.drafts.task = "t1".to_string();
    s.drafts.title = s.tasks[0].title.clone();
    s.drafts.title_from = s.tasks[0].title.clone();
    s.drafts.tag = " garden".to_string();
    s.commit_drafts();
    assert_eq!(s.tasks[0].tags, ["garden"]);
    assert!(s.drafts.tag.is_empty());
}

#[test]
fn a_reminder_set_after_a_snooze_is_the_one_that_stays() {
    let (mut s, _dir) = state();
    s.snooze("t1", at(5, 8, 45));
    s.tasks[0].reminder = Some(Reminder::Before(60));
    let next = s.toggle_done(0, at(5, 9, 10)).expect("the next occurrence");
    assert_eq!(s.tasks[next].reminder, Some(Reminder::Before(60)));
}

#[test]
fn notes_being_typed_are_kept_without_a_blur_and_the_title_waits() {
    let (mut s, _dir) = state();
    s.drafts.task = "t1".to_string();
    s.drafts.title = "Wat".to_string();
    s.drafts.notes = "the ferns too".to_string();
    s.keep_typed_notes();
    assert_eq!(s.tasks[0].notes, "the ferns too");
    assert_eq!(s.tasks[0].title, "Water");
    assert!(s.is_busy(), "its file is queued");
}

#[test]
fn a_task_dropped_on_today_repeats_from_its_new_day() {
    let (mut s, _dir) = state();
    s.tasks[0].repeat = Some(Repeat::monthly().on_month_day(5));
    s.drag = Some("t1".to_string());
    let _ = s.apply_drop(crate::nav::DropEffect::DueToday, at(7, 10, 0));
    assert_eq!(s.tasks[0].due, Some(day(7)));
    assert_eq!(s.tasks[0].repeat.as_ref().and_then(|r| r.month_day), Some(7));
}

#[test]
fn a_task_added_before_the_files_were_read_stays() {
    let (mut s, _dir) = state();
    s.take_scan(TaskScan::default(), at(1, 8, 0), "Tasks");
    assert_eq!((s.lists.len(), s.tasks.len()), (1, 1));
}
