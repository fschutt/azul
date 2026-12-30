//! When the window goes and when it stays. No window and no disk.

use super::*;
use crate::lib_test::app_with_slash_file;

fn full() -> Kept {
    Kept::No("the disk is full".to_string())
}

/// A cutout is dropped on the board and Cmd+W follows at once: the window goes when the file has it, not before.
#[test]
fn a_close_waits_for_the_board_that_is_being_written() {
    let mut s = app_with_slash_file();
    assert_eq!(s.asked_to_close(&Kept::Yes, &Kept::OnItsWay), MainClose::Wait);
    assert_eq!(s.board_landed(&Kept::OnItsWay), None, "a change that came in meanwhile is written too");
    assert_eq!(s.board_landed(&Kept::Yes), Some(MainClose::Close));
    assert_eq!(s.asked_to_close(&Kept::Yes, &Kept::Yes), MainClose::Close, "the close of the app is asked about like any other");
    assert_eq!(s.problem, None);
}

#[test]
fn a_board_that_is_written_closes_no_window_by_itself() {
    let mut s = app_with_slash_file();
    assert_eq!(s.board_landed(&Kept::Yes), None);
    assert_eq!(s.board_landed(&full()), None);
}

#[test]
fn a_board_that_the_disk_refuses_holds_the_window_once() {
    let _words = crate::l10n::in_english();
    let mut s = app_with_slash_file();
    assert_eq!(s.asked_to_close(&Kept::Yes, &Kept::OnItsWay), MainClose::Wait);
    assert_eq!(s.board_landed(&full()), Some(MainClose::Tell));
    assert_eq!(s.problem.as_deref(), Some("Not saved: the disk is full. Close the window again to quit without saving."));
    assert_eq!(s.asked_to_close(&Kept::Yes, &full()), MainClose::Close, "the person knows and closes all the same");
}

#[test]
fn marks_that_the_disk_refuses_are_said_at_once_and_not_after_the_board() {
    let _words = crate::l10n::in_english();
    let mut s = app_with_slash_file();
    assert_eq!(s.asked_to_close(&full(), &Kept::OnItsWay), MainClose::Tell);
    assert_eq!(s.board_landed(&Kept::Yes), None, "the window stays until the person closes it again");
    assert_eq!(s.asked_to_close(&full(), &Kept::Yes), MainClose::Close);
}
