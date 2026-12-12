//! The import file field of the Data settings: the name of a file the picker gave, what the person typed otherwise.

use std::sync::Arc;

use azul_pim::testing::TempDir;
use azul_storage::LocalDrive;

use super::*;

fn state() -> (Tasks, TempDir) {
    let dir = TempDir::create();
    let s = Tasks::new(Arc::new(LocalDrive::new(&dir.0)), dir.0.clone(), View::Smart(Smart::All));
    (s, dir)
}

#[test]
fn a_file_the_picker_gave_shows_its_name_and_no_folder() {
    let (mut s, _dir) = state();
    s.import_path = "/Users/someone/Documents/exports/tasks.ics".to_string();
    s.import_arrived = true;
    assert_eq!(s.import_field_text(), "tasks.ics");
    assert_eq!(s.import_path, "/Users/someone/Documents/exports/tasks.ics", "the file is still read from its path");
}

#[test]
fn what_the_person_typed_is_shown_as_typed() {
    let (mut s, _dir) = state();
    s.import_path = "/tmp/tasks.ics".to_string();
    s.import_arrived = false;
    assert_eq!(s.import_field_text(), "/tmp/tasks.ics");
}

#[test]
fn a_new_state_has_an_empty_field() {
    let (s, _dir) = state();
    assert_eq!(s.import_field_text(), "");
}
