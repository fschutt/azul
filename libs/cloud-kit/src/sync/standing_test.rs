//! One rule: up to date only when every file of the folder is on the drive in its newest version.

use super::{behind, Behind, Why, NAMES};
use crate::sync::{
    problems::{Code, Problem, ProblemList},
    session::{FileRecord, SyncStates},
};

fn list(problems: Vec<Problem>) -> ProblemList {
    let mut list = ProblemList::default();
    list.publish(problems, true, 1_798_000_000);
    list
}

fn said(problems: Vec<Problem>) -> Option<Behind> {
    behind(&SyncStates::default(), &list(problems), false)
}

#[test]
fn nothing_wrong_is_up_to_date_and_so_are_notes_about_files_that_are_there() {
    assert_eq!(said(Vec::new()), None);
    let notes = [Code::Portability, Code::DisplayRisk, Code::XattrsNotSynced, Code::ServerRestored, Code::WatchLimited];
    assert_eq!(said(notes.iter().map(|code| Problem::new(*code, "a.txt", "a note")).collect()), None);
}

#[test]
fn every_code_that_keeps_a_file_from_the_drive_says_so() {
    // Told through serde, so that a code added later is asked for here: an unknown one is in no list.
    for code in Code::ALL {
        let found = said(vec![Problem::new(*code, "a.txt", "why")]);
        assert_eq!(found.is_some(), Why::of(*code).is_some(), "{code:?}");
        if code.holds_back() {
            assert!(found.is_some(), "{code:?} keeps a change from the drive, and the folder is called up to date");
        }
    }
}

#[test]
fn the_state_says_the_most_pressing_reason_how_many_files_and_the_first_names() {
    let mut problems: Vec<Problem> = (0..5)
        .map(|i| Problem::new(Code::QuotaExceeded, &format!("photos/{i}.jpg"), "the drive is full"))
        .collect();
    problems.push(Problem::new(Code::BadName, "a:b.txt", "a name"));
    problems.push(Problem::new(Code::Settling, "film.mov", "is being written"));
    let found = said(problems).expect("not up to date");
    assert_eq!((found.why, found.count, found.others), (Why::DriveFull, 5, 2));
    assert_eq!(found.names, ["photos/0.jpg", "photos/1.jpg", "photos/2.jpg"]);
    assert_eq!(found.names.len(), NAMES);
    assert!(found.since.is_some());
}

#[test]
fn problems_that_are_only_counted_are_counted_here_too() {
    let mut problems = vec![Problem::new(Code::TooLarge, "one.bin", "too large")];
    problems.push(Problem::left_out(Code::TooLarge, 4_000));
    assert_eq!(said(problems).map(|b| b.count), Some(4_001));
}

#[test]
fn a_name_that_misleads_is_shown_as_what_it_is() {
    let found = said(vec![Problem::new(Code::BadRemoteName, "gnp.\u{202e}exe", "a name")]).unwrap();
    assert_eq!(found.names, ["gnp.<U+202E>exe"]);
}

#[test]
fn a_pass_that_did_not_end_and_a_refusing_drive_are_not_up_to_date_without_any_file_named() {
    let states = SyncStates { last_pass: Some(1), ..SyncStates::default() };
    assert_eq!(behind(&states, &list(Vec::new()), true).map(|b| b.why), Some(Why::Unfinished));
    let states = SyncStates { read_only: true, ..states };
    assert_eq!(behind(&states, &list(Vec::new()), false).map(|b| b.why), Some(Why::ReadOnly));
}

#[test]
fn the_states_alone_are_enough_when_the_list_was_lost() {
    let mut states = SyncStates::default();
    states.skipped.insert("socket".to_string(), "not a regular file".to_string());
    states.files.insert("b.txt".to_string(), FileRecord { error: Some("refused".to_string()), ..FileRecord::default() });
    let found = behind(&states, &ProblemList::default(), false).unwrap();
    assert_eq!((found.why, found.count, found.others), (Why::Other, 1, 1), "a refused file before a socket");
    assert_eq!(found.names, ["b.txt"]);
}
