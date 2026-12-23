//! What another device writes into the task folder, in the window's state: the fields being typed into,
//! the selection, "Undo", the values a conflict keeps.

use std::collections::HashMap;

use azul_pim::{task_merge::merge_file, task_sync::read, testing::TempDir};
use azul_storage::LocalDrive;

use super::*;
use crate::model::{Attachment, Priority};

/// A window on `dir`, its files read.
fn window(dir: &TempDir) -> Tasks {
    let mut s = Tasks::new(Arc::new(LocalDrive::new(&dir.0)), dir.0.clone(), View::Smart(Smart::All));
    look(&mut s);
    save(&mut s);
    s
}

fn look(s: &mut Tasks) -> News {
    let scan = read(&*s.drive, &s.task_files.stamps(), now()).expect("a scan");
    s.take_scan(scan, now(), "Tasks")
}

fn save(s: &mut Tasks) -> News {
    let Some(batch) = s.queue.take() else {
        return News::default();
    };
    let saved = store::save(&*s.drive, s.task_files.checked(batch, &s.queue), merge_file);
    s.queue.finish(saved.failed.clone());
    s.take_saved(&saved, now())
}

/// Two windows on one folder that show the task `t1`, selected in both.
fn two() -> (TempDir, Tasks, Tasks) {
    let dir = TempDir::create();
    let mut x = window(&dir);
    let list = x.lists[0].id.clone();
    x.tasks.push(Task::new("t1".into(), list, "Pay rent".into(), now()));
    x.save_task(0);
    save(&mut x);
    let mut y = window(&dir);
    for s in [&mut x, &mut y] {
        s.select("t1", false, false);
        s.sync_drafts();
    }
    (dir, x, y)
}

fn type_notes(s: &mut Tasks, text: &str) {
    s.drafts.writing = true;
    s.drafts.notes = text.into();
}

/// "Could not be read again" went to the terminal only: the window showed the tasks of an hour ago as if they were today's.
#[test]
fn a_folder_that_is_away_is_said_until_it_is_back() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::create();
    let mut s = Tasks::new(Arc::new(LocalDrive::new(&dir.0)), dir.0.clone(), View::Smart(Smart::All));
    assert_eq!((s.reading.is_over(), s.reading.words().as_str()), (false, ""));
    s.reading = s.reading.failed("no disk".into());
    assert_eq!((&s.reading, s.reading.words().as_str()), (&Reading::Refused("no disk".into()), "The tasks could not be read: no disk"));
    look(&mut s);
    assert_eq!(s.reading, Reading::Read);
    s.reading = s.reading.failed("no disk".into());
    assert_eq!((&s.reading, s.reading.words().as_str()), (&Reading::Away("no disk".into()), "The tasks folder is not there: no disk"));
    look(&mut s);
    assert_eq!((&s.reading, s.lists.len()), (&Reading::Read, 1), "it is no first look again");
}

#[test]
fn the_first_look_at_an_empty_folder_makes_one_list_and_a_second_window_none() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::create();
    let x = window(&dir);
    assert_eq!((x.lists.len(), x.lists[0].name.as_str(), &x.reading), (1, "Tasks", &Reading::Read));
    let mut y = window(&dir);
    assert_eq!(y.lists, x.lists);
    assert_eq!(look(&mut y), News::default());
}

#[test]
fn text_being_typed_stays_when_another_device_changes_the_task() {
    let _words = crate::l10n::in_english();
    let (_dir, mut x, mut y) = two();
    type_notes(&mut y, "call the ba");
    x.tasks[0].priority = Priority::High;
    x.save_task(0);
    save(&mut x);
    look(&mut y);
    assert_eq!(y.tasks[0].priority, Priority::High);
    assert_eq!((y.drafts.notes.as_str(), y.tasks[0].notes.as_str()), ("call the ba", "call the ba"));
    // The typing goes on and is saved with the other device's change.
    type_notes(&mut y, "call the bank");
    y.commit_drafts();
    save(&mut y);
    look(&mut x);
    assert_eq!((x.tasks[0].notes.as_str(), x.tasks[0].priority), ("call the bank", Priority::High));
}

#[test]
fn notes_typed_on_two_devices_at_once_are_both_kept_and_mine_stay_in_the_field() {
    let _words = crate::l10n::in_english();
    let (_dir, mut x, mut y) = two();
    type_notes(&mut x, "from the phone");
    x.commit_drafts();
    save(&mut x);
    type_notes(&mut y, "from the laptop");
    let news = look(&mut y);
    assert_eq!(news.conflicts, ["t1"]);
    assert!(y.notice.contains("Pay rent"), "{}", y.notice);
    assert!(!y.refresh_drafts(), "the field is not touched");
    assert_eq!((y.drafts.notes.as_str(), y.tasks[0].notes.as_str()), ("from the laptop", "from the laptop"));
    assert_eq!(y.tasks[0].kept[0].value, "from the phone");
    assert!(y.take_kept("t1", 0).is_empty());
    assert_eq!((y.drafts.notes.as_str(), y.tasks[0].kept[0].value.as_str()), ("from the phone", "from the laptop"));
    y.drop_kept("t1", 0);
    save(&mut y);
    look(&mut x);
    assert_eq!((x.tasks[0].notes.as_str(), x.tasks[0].kept.len()), ("from the phone", 0));
}

#[test]
fn notes_changed_elsewhere_under_an_open_field_are_not_written_over() {
    let _words = crate::l10n::in_english();
    let (_dir, mut x, mut y) = two();
    type_notes(&mut y, "one");
    y.commit_drafts();
    save(&mut y);
    look(&mut x);
    x.refresh_drafts();
    type_notes(&mut x, "one two");
    x.commit_drafts();
    save(&mut x);
    // y's field still has the keyboard: it shows "one", the task has "one two".
    look(&mut y);
    assert_eq!((y.drafts.notes.as_str(), y.tasks[0].notes.as_str()), ("one", "one two"));
    y.keep_typed_notes();
    assert_eq!(y.tasks[0].notes, "one two", "nothing was typed since");
    type_notes(&mut y, "one!");
    y.keep_typed_notes();
    assert_eq!((y.tasks[0].notes.as_str(), y.tasks[0].kept[0].value.as_str()), ("one!", "one two"));
    // Without the keyboard the field follows the task.
    save(&mut y);
    look(&mut x);
    x.drafts.writing = false;
    assert!(x.refresh_drafts());
    assert_eq!(x.drafts.notes, "one!");
}

#[test]
fn a_title_half_typed_waits_and_the_other_title_is_kept() {
    let _words = crate::l10n::in_english();
    let (_dir, mut x, mut y) = two();
    x.drafts.title = "Pay the rent".into();
    x.commit_drafts();
    save(&mut x);
    y.drafts.writing = true;
    y.drafts.title = "Pay rent and".into();
    look(&mut y);
    assert_eq!((y.drafts.title.as_str(), y.tasks[0].title.as_str()), ("Pay rent and", "Pay the rent"));
    y.commit_drafts();
    assert_eq!((y.tasks[0].title.as_str(), y.tasks[0].kept[0].value.as_str()), ("Pay rent and", "Pay the rent"));
}

#[test]
fn a_deleted_task_that_was_edited_elsewhere_is_back_with_its_files() {
    let _words = crate::l10n::in_english();
    let (_dir, mut x, mut y) = two();
    x.tasks[0].attachments.push(Attachment { name: "a.pdf".into(), size: 1 });
    x.save_task(0);
    save(&mut x);
    look(&mut y);
    x.tasks[0].flagged = true;
    x.save_task(0);
    save(&mut x);
    assert!(y.delete_tasks(&["t1".to_string()]).is_empty());
    assert_eq!(y.undo.as_ref().map(|u| u.prefixes.len()), Some(1));
    save(&mut y);
    assert_eq!(y.tasks.len(), 1);
    assert!(y.tasks[0].flagged && y.undo.is_none(), "nothing deletes its files any more");
}

#[test]
fn a_task_deleted_elsewhere_leaves_the_selection_and_the_window() {
    let _words = crate::l10n::in_english();
    let (_dir, mut x, mut y) = two();
    y.banners.push("t1".into());
    x.delete_tasks(&["t1".to_string()]);
    save(&mut x);
    look(&mut y);
    assert_eq!(y.tasks.len(), 1, "a file may be away for a moment");
    look(&mut y);
    assert!(y.tasks.is_empty() && y.banners.is_empty() && y.selection.is_empty());
    assert!(y.drafts.task.is_empty());
}

#[test]
fn a_removed_file_comes_back_with_undo_and_is_deleted_without_it() {
    let _words = crate::l10n::in_english();
    let (_dir, mut x, _y) = two();
    let list = x.tasks[0].list.clone();
    let key = model::attachment_key(&list, "t1", "a.pdf").unwrap();
    x.drive.put(&key, b"1").unwrap();
    x.tasks[0].attachments.push(Attachment { name: "a.pdf".into(), size: 1 });
    assert!(x.remove_file(0, 0).is_empty());
    assert!(x.tasks[0].attachments.is_empty() && x.drive.get(&key).is_ok());
    x.undo_delete();
    assert_eq!(x.tasks[0].attachments.len(), 1);
    x.remove_file(0, 0);
    x.tasks[0].attachments.push(Attachment { name: "b.pdf".into(), size: 1 });
    assert_eq!(x.remove_file(0, 0), [key.clone()]);
    assert_eq!(store::delete_files(&*x.drive, &key).unwrap(), 1);
    assert!(x.drive.get(&key).is_err());
    // A close with "Undo" on the screen waits until the file is gone.
    save(&mut x);
    assert!(!x.is_busy() && x.undo.is_some());
    x.end_undo();
    assert!(x.is_busy() && x.undo.is_none());
    assert_eq!(x.doomed_files, [model::attachment_key(&list, "t1", "b.pdf").unwrap()]);
}

#[test]
fn a_list_renamed_elsewhere_shows_and_a_name_being_typed_wins_over_it() {
    let _words = crate::l10n::in_english();
    let (_dir, mut x, mut y) = two();
    y.open_list_drafts(0);
    x.open_list_drafts(0);
    x.drafts.list_name = "Home".into();
    x.commit_list_drafts();
    save(&mut x);
    look(&mut y);
    assert!(y.refresh_drafts());
    assert_eq!(y.drafts.list_name, "Home");
    y.commit_list_drafts();
    assert!(y.queue.is_idle(), "an untouched field writes nothing");
    y.drafts.list_name = "House".into();
    x.drafts.list_name = "Flat".into();
    x.commit_list_drafts();
    save(&mut x);
    look(&mut y);
    y.commit_list_drafts();
    assert_eq!((y.lists[0].name.as_str(), y.lists[0].kept[0].value.as_str()), ("House", "Flat"));
    y.take_list_kept(&y.lists[0].id.clone(), 0);
    assert_eq!((y.lists[0].name.as_str(), y.drafts.list_name.as_str()), ("Flat", "Flat"));
}

#[test]
fn a_step_that_was_typed_is_added_when_the_selection_moves_on() {
    let _words = crate::l10n::in_english();
    let (_dir, mut x, _y) = two();
    x.drafts.step = " Send it ".into();
    x.commit_drafts();
    assert_eq!(x.tasks[0].subtasks[0].title, "Send it");
    assert!(x.drafts.step.is_empty());
    x.commit_drafts();
    assert_eq!(x.tasks[0].subtasks.len(), 1);
}

#[test]
fn every_kept_value_is_said_in_words() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::create();
    let mut s = window(&dir);
    s.lists[0].name = "Home".into();
    let list = s.lists[0].id.clone();
    let today = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
    let words: HashMap<&str, String> = [
        (task_merge::TITLE, "Rent".to_string()),
        (task_merge::DUE, "2026-12-22 09:00".to_string()),
        (task_merge::PRIORITY, "high".to_string()),
        (task_merge::REMINDER, "before 15".to_string()),
        (task_merge::REPEAT, r#"{"every":1,"unit":"day"}"#.to_string()),
        (task_merge::LIST, list),
    ]
    .into_iter()
    .map(|(field, value)| {
        let kept = model::Kept { field: field.into(), value };
        assert!(crate::ui_kept::field_name(field).is_some());
        (field, crate::ui_kept::value_text(&s, &kept, today).unwrap_or_else(|| panic!("{field} is not said")))
    })
    .collect();
    assert_eq!(words[task_merge::DUE], "Tomorrow 09:00");
    assert_eq!(words[task_merge::PRIORITY], "High");
    assert_eq!(words[task_merge::LIST], "Home");
    let gone = model::Kept { field: task_merge::LIST.into(), value: "gone".into() };
    assert_eq!(crate::ui_kept::value_text(&s, &gone, today), None);
}

#[test]
fn a_task_deleted_elsewhere_stays_while_something_is_typed_into_it() {
    let _words = crate::l10n::in_english();
    let (_dir, mut x, mut y) = two();
    y.drafts.step = "Ask the ba".into();
    x.delete_tasks(&["t1".to_string()]);
    save(&mut x);
    look(&mut y);
    look(&mut y);
    assert_eq!((y.tasks.len(), y.drafts.step.as_str()), (1, "Ask the ba"));
    save(&mut y);
    look(&mut x);
    assert_eq!(x.tasks.len(), 1);
}
