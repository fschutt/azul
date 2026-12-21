use azul::dom::SessionChange as S;

use super::{verdict, Verdict};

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
