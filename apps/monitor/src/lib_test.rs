//! The window's keys and the end-process question.

use super::*;
use crate::model::{ProcSample, Snapshot};

#[test]
fn the_macs_delete_key_ends_a_process_too() {
    assert!(ends_a_process(VirtualKeyCode::Delete, false));
    assert!(ends_a_process(VirtualKeyCode::Delete, true));
    assert!(ends_a_process(VirtualKeyCode::Back, true));
    assert!(!ends_a_process(VirtualKeyCode::Back, false), "Backspace elsewhere");
}

/// The answer to an old question must not end the process that got the id since.
#[test]
fn a_question_about_a_process_that_ended_is_outlived() {
    let question = Confirm { pid: 7, name: "cargo".to_string(), user: String::new(), other_user: false };
    let reading = |pid: u32, name: &str| {
        let mut model = Model::new();
        model.apply(Snapshot {
            processes: vec![ProcSample { pid, name: name.to_string(), ..ProcSample::default() }],
            ..Snapshot::default()
        });
        model
    };
    assert!(!question.outlived(&reading(7, "cargo")));
    assert!(question.outlived(&reading(8, "cargo")), "it ended");
    assert!(question.outlived(&reading(7, "sshd")), "another process has its id");
}
