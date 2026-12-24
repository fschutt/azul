use super::{verdict, Verdict};

#[test]
fn more_than_the_time_acts_behind_the_other_app_and_when_he_is_back() {
    for has_focus in [false, true] {
        assert_eq!(verdict(has_focus, 5_001, 5), Verdict::Act);
        assert_eq!(verdict(has_focus, 1, 0), Verdict::Act, "0: every absence");
    }
}

#[test]
fn five_seconds_sharp_are_not_more() {
    assert_eq!(verdict(true, 5_000, 5), Verdict::Here);
    assert_eq!(verdict(false, 5_000, 5), Verdict::Wait);
}

/// The focus is with a dialog of the app, or with the question of the system: the length stays 0, and the looks go on.
#[test]
fn a_window_without_the_focus_is_looked_at_again() {
    assert_eq!(verdict(false, 0, 5), Verdict::Wait);
    assert_eq!(verdict(true, 0, 5), Verdict::Here);
}
