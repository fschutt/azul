//! The selection and the list's scroll: the first task of a view is selected, a choice holds against the
//! scroll until the list is scrolled on, a scroll moves the selection to the task at the top edge, several
//! tasks picked together stay picked, a board has no rows.

use std::sync::Arc;

use azul_pim::testing::TempDir;
use azul_storage::LocalDrive;

use super::*;

/// A store with one list "a" holding `n` open tasks `t00`, `t01`, ... in that manual order.
fn state_with(n: usize) -> (Tasks, TempDir) {
    let dir = TempDir::create();
    let mut s = Tasks::new(Arc::new(LocalDrive::new(&dir.0)), dir.0.clone(), View::Smart(Smart::All));
    let at = now();
    s.lists = vec![TaskList::new("a".into(), "Work".into(), 1)];
    for i in 0..n {
        let mut t = Task::new(format!("t{i:02}"), "a".into(), format!("task {i}"), at);
        t.order = i64::try_from(i + 1).unwrap_or(0) * views::ORDER_STEP;
        s.tasks.push(t);
    }
    s.reading = Reading::Read;
    (s, dir)
}

fn selected(s: &Tasks) -> Option<&str> {
    s.selected_task().map(|t| t.id.as_str())
}

#[test]
fn showing_a_view_selects_the_first_task_so_the_preview_shows_the_top_of_the_list() {
    let (mut s, _dir) = state_with(5);
    assert!(s.selection.is_empty());
    s.show(View::List("a".into()));
    assert_eq!(selected(&s), Some("t00"));
    // a list with no tasks selects nothing
    s.tasks.clear();
    s.selection.clear();
    s.show(View::List("a".into()));
    assert_eq!(selected(&s), None);
}

#[test]
fn a_choice_holds_the_selection_until_the_list_is_scrolled_on_and_then_the_top_edge_wins() {
    let (mut s, _dir) = state_with(12);
    s.show(View::List("a".into()));
    // the reader taps the sixth task while the top row is 0
    s.select("t05", false, false);
    assert_eq!(selected(&s), Some("t05"));
    // the list reports a scroll that left the top edge where it was: the choice holds
    assert!(!s.scrolled(0, 7));
    assert_eq!(selected(&s), Some("t05"));
    // scrolled on by four rows: the task at the top edge is the selection now
    assert!(s.scrolled(4, 11));
    assert_eq!(selected(&s), Some("t04"));
    // the same report again changes nothing
    assert!(!s.scrolled(4, 11));
    assert_eq!(selected(&s), Some("t04"));
}

#[test]
fn an_arrow_key_steps_the_selection_and_the_choice_holds_against_the_scroll_too() {
    let (mut s, _dir) = state_with(12);
    s.show(View::List("a".into()));
    s.step_selection(true, false);
    assert_eq!(selected(&s), Some("t01"));
    assert!(!s.scrolled(0, 6), "the key's choice holds");
    assert_eq!(selected(&s), Some("t01"));
}

#[test]
fn tasks_picked_together_stay_picked_while_the_list_scrolls() {
    let (mut s, _dir) = state_with(12);
    s.show(View::List("a".into()));
    s.select("t01", false, false);
    s.select("t03", false, true);
    assert_eq!(s.selection.len(), 2);
    assert!(!s.scrolled(6, 12));
    assert_eq!(s.selection.len(), 2);
}

#[test]
fn a_boards_columns_and_the_planned_month_have_no_rows_to_follow() {
    let _words = crate::l10n::in_english();
    let (mut s, _dir) = state_with(3);
    s.show(View::List("a".into()));
    assert!(!s.list_rows(now()).is_empty());
    s.board = true;
    assert!(!s.shows_list());
    assert!(s.list_rows(now()).is_empty());
    assert!(!s.scrolled(0, 3), "no rows, nothing follows");
    s.board = false;
    s.show(View::Smart(Smart::Scheduled));
    s.planned_month = true;
    assert!(!s.shows_list());
}

#[test]
fn deleting_the_selected_task_leaves_the_first_one_selected() {
    let _words = crate::l10n::in_english();
    let (mut s, _dir) = state_with(4);
    s.show(View::List("a".into()));
    s.select("t02", false, false);
    let gone = s.delete_tasks(&["t02".to_string()]);
    assert!(gone.is_empty(), "nothing was deleted before: no folder to remove");
    assert_eq!(selected(&s), Some("t00"));
}

#[test]
fn the_rows_of_all_are_a_title_per_list_then_its_tasks() {
    let _words = crate::l10n::in_english();
    let (mut s, _dir) = state_with(2);
    s.lists.push(TaskList::new("b".into(), "Home".into(), 2));
    s.tasks.push(Task::new("h0".into(), "b".into(), "home".into(), now()));
    s.show(View::Smart(Smart::All));
    assert_eq!(s.list_rows(now()), vec![None, Some(0), Some(1), None, Some(2)]);
}

#[test]
fn the_folded_completed_section_is_one_row_until_it_is_opened() {
    let _words = crate::l10n::in_english();
    let (mut s, _dir) = state_with(2);
    let mut done = Task::new("d0".into(), "a".into(), "done".into(), now());
    done.completed = Some(now());
    s.tasks.push(done);
    s.show(View::List("a".into()));
    // two open tasks, then the fold row
    assert_eq!(s.list_rows(now()), vec![Some(0), Some(1), None]);
    s.completed_open = true;
    assert_eq!(s.list_rows(now()), vec![Some(0), Some(1), None, Some(2)]);
}
