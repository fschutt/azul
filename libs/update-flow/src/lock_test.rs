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

#[test]
fn a_folder_that_cannot_be_made_is_not_busy() {
    let folder = Folder::new("lock-file");
    std::fs::write(folder.path().join("x"), "x").unwrap();
    assert!(matches!(take(&folder.path().join("x")).unwrap_err(), NoTurn::Failed(_)));
}
