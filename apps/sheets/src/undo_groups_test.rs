use super::*;

#[test]
fn a_step_that_is_no_group_is_one_raw_step_both_ways() {
    let mut groups = UndoGroups::default();
    assert_eq!(groups.undo_steps(true), 1);
    assert_eq!(groups.redo_steps(true), 1);
}

#[test]
fn nothing_to_undo_or_redo_is_no_step() {
    let mut groups = UndoGroups::default();
    groups.group(3);
    assert_eq!(groups.undo_steps(false), 0);
    assert_eq!(groups.redo_steps(false), 0);
    assert_eq!(groups, { let mut same = UndoGroups::default(); same.group(3); same }, "asking when there is nothing changes nothing");
}

#[test]
fn a_group_is_taken_back_whole_and_done_again_whole() {
    let mut groups = UndoGroups::default();
    groups.group(3);
    assert_eq!(groups.undo_steps(true), 3);
    assert_eq!(groups.redo_steps(true), 3);
    assert_eq!(groups.undo_steps(true), 3, "and back again, as often as asked");
}

#[test]
fn a_group_of_no_steps_is_no_group() {
    let mut groups = UndoGroups::default();
    groups.group(0);
    assert_eq!(groups, UndoGroups::default());
}

#[test]
fn two_filters_in_a_row_are_two_steps() {
    let mut groups = UndoGroups::default();
    groups.group(2);
    groups.group(4);
    assert_eq!(groups.undo_steps(true), 4);
    assert_eq!(groups.undo_steps(true), 2);
    assert_eq!(groups.undo_steps(true), 1, "below them lies a raw step");
    assert_eq!(groups.redo_steps(true), 1);
    assert_eq!(groups.redo_steps(true), 2);
    assert_eq!(groups.redo_steps(true), 4);
}

#[test]
fn a_raw_step_undone_on_top_of_the_redo_stack_keeps_the_group_below_it() {
    let mut groups = UndoGroups::default();
    groups.group(3);
    assert_eq!(groups.undo_steps(true), 3, "the group");
    assert_eq!(groups.undo_steps(true), 1, "a step that lay below it");
    // the redo stack is: the group, then the raw step on top
    assert_eq!(groups.redo_steps(true), 1);
    assert_eq!(groups.redo_steps(true), 3);
}

#[test]
fn a_change_after_a_group_ends_the_groups_and_the_redo_stack() {
    let mut groups = UndoGroups::default();
    groups.group(3);
    groups.undo_steps(true);
    groups.clear();
    assert_eq!(groups, UndoGroups::default());
    assert_eq!(groups.undo_steps(true), 1, "what lies below is one step at a time again");
}

#[test]
fn the_steps_made_count_a_group_once_and_leave_undo_and_redo_alone() {
    let mut groups = UndoGroups::default();
    groups.pushed(5);
    groups.group(5);
    assert_eq!(groups.made(), 1, "five runs of a filter are one step for Undo");
    groups.pushed(1);
    assert_eq!(groups.made(), 2);
    groups.undo_steps(true);
    groups.redo_steps(true);
    assert_eq!(groups.made(), 2, "Undo and Redo make no step");
    groups.clear();
    assert_eq!(groups.made(), 2, "ending the groups keeps the count of the steps that were made");
}

#[test]
fn steps_the_engine_took_back_itself_are_not_counted_and_the_count_does_not_go_below_none() {
    let mut groups = UndoGroups::default();
    groups.pushed(3);
    groups.retracted(2);
    assert_eq!(groups.made(), 1);
    groups.retracted(4);
    assert_eq!(groups.made(), 0);
}
