//! The history of the charts: Undo and Redo go through the same steps as the engine, in the same order. No window.

use super::*;
use crate::charts::{add, Edit};

fn charts_at(row: i32) -> Vec<ChartSpec> {
    let mut charts = Vec::new();
    add(&mut charts, 0, (row, 2), (1, 1, 5, 3)).expect("room for a chart");
    charts
}

#[test]
fn a_step_that_moved_the_charts_puts_them_back_on_undo_and_forward_on_redo() {
    let mut history = History::default();
    let before = charts_at(2);
    let after = charts_at(5);
    history.engine_steps(7, 1, &before, &after);
    let back = history.undo(true);
    assert!(back.engine, "the engine takes its own step back");
    assert_eq!(back.charts, Some(before.clone()));
    let again = history.redo(true);
    assert!(again.engine);
    assert_eq!(again.charts, Some(after));
    assert_eq!(history.depth(), (1, 0));
}

#[test]
fn a_step_that_left_the_charts_alone_carries_none() {
    let mut history = History::default();
    let charts = charts_at(2);
    history.engine_steps(3, 1, &charts, &charts);
    assert_eq!(history.undo(true), Turn { engine: true, charts: None });
    assert_eq!(history.redo(true), Turn { engine: true, charts: None });
}

#[test]
fn a_change_of_the_charts_alone_is_taken_back_without_the_engine() {
    let mut history = History::default();
    let with = charts_at(2);
    history.charts_step(with.clone(), Vec::new());
    let back = history.undo(true);
    assert!(!back.engine, "a deleted chart is no step of the engine");
    assert_eq!(back.charts, Some(with));
    let again = history.redo(true);
    assert!(!again.engine);
    assert_eq!(again.charts, Some(Vec::new()));
}

#[test]
fn steps_come_back_in_the_order_they_were_made_whoever_made_them() {
    let mut history = History::default();
    let a = charts_at(2);
    let b = charts_at(4);
    history.engine_steps(1, 1, &a, &a);
    history.charts_step(a.clone(), Vec::new());
    history.engine_steps(2, 1, &Vec::new(), &Vec::new());
    history.engine_steps(3, 1, &b, &b);
    let order: Vec<bool> = (0..4).map(|_| history.undo(true).engine).collect();
    assert_eq!(order, vec![true, true, false, true]);
    let order: Vec<bool> = (0..4).map(|_| history.redo(true).engine).collect();
    assert_eq!(order, vec![true, false, true, true]);
}

#[test]
fn a_command_of_several_areas_is_as_many_steps_as_the_engine_makes() {
    let mut history = History::default();
    let charts = charts_at(2);
    history.engine_steps(4, 3, &charts, &charts);
    assert_eq!(history.depth(), (3, 0));
    assert!(history.undo(true).engine);
    assert_eq!(history.depth(), (2, 1));
    history.engine_steps(5, 0, &charts, &charts);
    assert_eq!(history.depth(), (2, 1), "a message that makes no step leaves the lists as they are");
}

#[test]
fn a_new_change_ends_what_could_be_done_again() {
    let mut history = History::default();
    let charts = charts_at(2);
    history.engine_steps(1, 1, &charts, &charts);
    history.undo(true);
    assert_eq!(history.depth(), (0, 1));
    history.engine_steps(2, 1, &charts, &charts);
    assert_eq!(history.depth(), (1, 0));
}

#[test]
fn a_change_of_the_charts_after_an_undo_keeps_the_engine_steps_to_do_again_and_drops_the_charts_of_them() {
    let mut history = History::default();
    let before = charts_at(2);
    let after = charts_at(6);
    history.engine_steps(1, 1, &before, &after);
    history.undo(true);
    history.charts_step(before.clone(), Vec::new());
    let again = history.redo(true);
    assert!(again.engine, "the engine still has the step to do again");
    assert_eq!(again.charts, None, "and the charts stay as the later change left them");
}

#[test]
fn an_empty_history_leaves_undo_and_redo_to_the_engine() {
    let mut history = History::default();
    assert_eq!(history.undo(true), Turn { engine: true, charts: None });
    assert_eq!(history.redo(true), Turn { engine: true, charts: None });
    assert_eq!(history.depth(), (1, 0));
}

#[test]
fn an_undo_beyond_the_history_is_written_down_only_when_the_engine_took_a_step() {
    let mut history = History::default();
    let before = charts_at(1);
    let mut after = before.clone();
    crate::charts::shift_all(&mut after, Edit::InsertRows { sheet: 0, at: 0, count: 1 });
    assert_ne!(before, after);
    history.engine_steps(1, 1, &before, &after);
    // the one step of the history is taken back; one more Undo goes past it
    assert_eq!(history.undo(true).charts, Some(before));
    assert_eq!(history.depth(), (0, 1));
    // the engine has no step left: the Undo is a no-op, the Redo side keeps its one real entry
    assert_eq!(history.undo(false), Turn { engine: true, charts: None });
    assert_eq!(history.depth(), (0, 1), "no phantom step beside a real one");
    // the engine has an older step the history no longer holds: it is the next Redo
    assert_eq!(history.undo(true), Turn { engine: true, charts: None });
    assert_eq!(history.depth(), (0, 2));
    assert_eq!(history.redo(true), Turn { engine: true, charts: None });
    assert_eq!(history.redo(true).charts, Some(after));
}

#[test]
fn a_redo_beyond_the_history_is_written_down_only_when_the_engine_has_a_step() {
    let mut history = History::default();
    assert_eq!(history.redo(false), Turn { engine: true, charts: None });
    assert_eq!(history.depth(), (0, 0));
    assert_eq!(history.redo(true), Turn { engine: true, charts: None });
    assert_eq!(history.depth(), (1, 0));
    assert_eq!(history.redo(false), Turn { engine: true, charts: None });
    assert_eq!(history.depth(), (1, 0), "no phantom step beside a real one");
}

#[test]
fn a_command_that_made_no_step_loses_its_entry_and_the_charts_it_moved_come_back() {
    let mut history = History::default();
    let before = charts_at(2);
    let mut after = before.clone();
    crate::charts::shift_all(&mut after, Edit::InsertRows { sheet: 0, at: 1, count: 2 });
    assert_ne!(before, after);
    history.engine_steps(9, 1, &before, &after);
    assert_eq!(history.settled(9, 0, &after), Some(before));
    assert_eq!(history.depth(), (0, 0));
}

#[test]
fn a_command_that_made_no_step_leaves_charts_that_were_changed_since() {
    let mut history = History::default();
    let before = charts_at(2);
    let after = charts_at(4);
    history.engine_steps(9, 1, &before, &after);
    assert_eq!(history.settled(9, 0, &charts_at(8)), None);
    assert_eq!(history.depth(), (0, 0));
    assert_eq!(history.settled(0, 0, &after), None);
}

#[test]
fn a_command_that_made_several_steps_ends_with_that_many_entries_and_the_charts_come_back_with_the_last_undo() {
    let mut history = History::default();
    let before = charts_at(2);
    let after = charts_at(5);
    history.engine_steps(4, 1, &before, &after);
    assert_eq!(history.settled(4, 3, &after), None);
    assert_eq!(history.depth(), (3, 0));
    assert_eq!(history.settled(4, 3, &after), None, "a second answer for the same message adds no entry");
    assert_eq!(history.depth(), (3, 0));
    assert_eq!(history.undo(true), Turn { engine: true, charts: None });
    assert_eq!(history.undo(true), Turn { engine: true, charts: None });
    assert_eq!(history.undo(true), Turn { engine: true, charts: Some(before) });
}

#[test]
fn a_refused_command_that_made_some_steps_keeps_exactly_those() {
    let mut history = History::default();
    let before = charts_at(2);
    let after = charts_at(4);
    history.engine_steps(9, 1, &before, &after);
    assert_eq!(history.settled(9, 2, &after), None, "the charts stay where the steps left them");
    assert_eq!(history.depth(), (2, 0));
}

#[test]
fn a_command_taken_back_before_its_answer_is_completed_on_the_redo_side() {
    let mut history = History::default();
    let before = charts_at(2);
    let after = charts_at(5);
    history.engine_steps(5, 1, &before, &after);
    assert_eq!(history.undo(true).charts, Some(before.clone()));
    assert_eq!(history.settled(5, 3, &before), None);
    assert_eq!(history.depth(), (0, 3));
    assert_eq!(history.redo(true).charts, Some(after));
    assert_eq!(history.redo(true), Turn { engine: true, charts: None });
    assert_eq!(history.redo(true), Turn { engine: true, charts: None });
    assert_eq!(history.depth(), (3, 0));
}

#[test]
fn the_history_is_kept_to_its_most_entries_and_the_oldest_go() {
    let mut history = History::default();
    let charts = charts_at(2);
    for seq in 1..=(MAX_ENTRIES as u64 + 20) {
        history.engine_steps(seq, 1, &charts, &charts);
    }
    assert_eq!(history.depth().0, MAX_ENTRIES);
    history.clear();
    assert_eq!(history.depth(), (0, 0));
}
