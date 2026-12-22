use azul::dom::SessionChange as S;

use super::{look, verdict, Verdict};

#[test]
fn an_absence_longer_than_the_time_acts_when_it_ends() {
    assert_eq!(verdict(Some(S::Resumed), 5_001, 5), Verdict::Act);
    assert_eq!(verdict(Some(S::Resumed), 5_000, 5), Verdict::Nothing, "not MORE than five");
    assert_eq!(verdict(Some(S::Resumed), 800, 5), Verdict::Nothing);
    assert_eq!(verdict(Some(S::Resumed), 1, 0), Verdict::Act, "0: every absence");
}

#[test]
fn an_absence_that_lasts_acts_behind_the_lock_screen() {
    assert_eq!(verdict(Some(S::Suspended), 1_000, 5), Verdict::Wait);
    assert_eq!(verdict(Some(S::WillSleep), 4_999, 5), Verdict::Wait);
    assert_eq!(verdict(Some(S::Locked), 6_000, 5), Verdict::Act);
}

#[test]
fn an_app_that_heard_of_nothing_does_nothing() {
    assert_eq!(verdict(None, 0, 0), Verdict::Nothing);
    assert_eq!(verdict(None, u64::MAX, u64::MAX), Verdict::Nothing);
}

#[test]
fn a_look_acts_while_the_absence_lasts() {
    assert_eq!(look(Some(S::Suspended), None, 5_100, 5), Verdict::Wait, "the first look notes the time");
    assert_eq!(look(Some(S::Suspended), Some(5_100), 5_600, 5), Verdict::Act);
    assert_eq!(look(Some(S::Locked), Some(4_100), 4_600, 5), Verdict::Wait);
    assert_eq!(look(Some(S::Woke), Some(5_100), 5_600, 5), Verdict::Act, "awake, and still locked");
    assert_eq!(look(Some(S::Resumed), Some(5_100), 5_600, 5), Verdict::Nothing, "the callback answers");
}

/// The system tells of the unlock or the wake when the app is back already: a user who signed in again must
/// not be signed out by that, and the looks end.
#[test]
fn an_unlock_told_late_neither_acts_again_nor_keeps_the_looks_going() {
    for late in [S::Unlocked, S::Woke] {
        for ms in [800, 20_000] {
            assert_eq!(look(Some(late), None, ms, 5), Verdict::Wait);
            assert_eq!(look(Some(late), Some(ms), ms, 5), Verdict::Nothing, "{late:?} after {ms} ms");
        }
    }
}
