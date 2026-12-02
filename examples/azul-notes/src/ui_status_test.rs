//! The status line's rules.

use super::*;

#[test]
fn only_a_failed_save_is_an_error() {
    assert!(is_error(&Status::Error("disk full".into())));
    for ok in [Status::Idle, Status::Editing, Status::Saving, Status::Saved] {
        assert!(!is_error(&ok), "{ok:?}");
    }
}
