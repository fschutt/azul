//! The status line's rules.

use super::*;

#[test]
fn only_a_failed_save_is_an_error() {
    assert!(is_error(&Status::Error("disk full".into())));
    for ok in [Status::Idle, Status::Editing, Status::Saving, Status::Saved] {
        assert!(!is_error(&ok), "{ok:?}");
    }
}

#[test]
fn a_phone_has_no_standing_status_line_and_says_a_notice_or_a_failed_save() {
    let failed = Status::Error("disk full".to_string());
    assert!(is_silent(true, "", &Status::Saved), "nothing to say");
    assert!(is_silent(true, "", &Status::Editing));
    assert!(!is_silent(true, "Exported", &Status::Saved), "a notice is said");
    assert!(!is_silent(true, "", &failed), "a failed save is said");
    assert!(!is_silent(false, "", &Status::Saved), "a desktop keeps its status line");
}
