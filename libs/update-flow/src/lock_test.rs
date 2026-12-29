use super::*;
use crate::flow::tests::Folder;

#[test]
fn one_at_a_time_and_free_again() {
    let folder = Folder::new("lock");
    let turn = take(folder.path()).unwrap();
    assert_eq!(take(folder.path()).unwrap_err(), NoTurn::Busy);
    drop(turn);
    // the file is still there and stops nobody
    assert!(folder.path().join(LOCK_FILE).is_file());
    assert!(take(folder.path()).is_ok());
}

/// A program that starts while the turn ends has a copy of the open file for a moment. `try_clone` makes the same copy and keeps it.
#[test]
fn it_is_free_while_a_starting_program_still_has_the_file() {
    let folder = Folder::new("lock-copy");
    let turn = take(folder.path()).unwrap();
    let copy = turn.file.try_clone().unwrap();
    assert_eq!(take(folder.path()).unwrap_err(), NoTurn::Busy);
    drop(turn);
    assert!(take(folder.path()).is_ok());
    drop(copy);
}

#[test]
fn a_folder_that_cannot_be_made_is_not_busy() {
    let folder = Folder::new("lock-file");
    std::fs::write(folder.path().join("x"), "x").unwrap();
    assert!(matches!(take(&folder.path().join("x")).unwrap_err(), NoTurn::Failed(_)));
}
