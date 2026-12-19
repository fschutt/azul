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
fn no_window_has_a_standing_status_line_and_the_footer_says_a_notice_or_a_failed_save() {
    let failed = Status::Error("disk full".to_string());
    assert!(is_silent("", &Status::Saved), "nothing to say");
    assert!(is_silent("", &Status::Editing));
    assert!(!is_silent("Exported", &Status::Saved), "a notice is said");
    assert!(!is_silent("", &failed), "a failed save is said");
}
