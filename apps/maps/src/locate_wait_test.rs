use super::*;

#[test]
fn the_systems_question_may_stand_as_long_as_it_takes() {
    let mut ticks = 0;
    for _ in 0..10 * LOCATE_TIMEOUT_TICKS {
        match locate_wait(ticks, false, true) {
            LocateWait::Wait(n) => ticks = n,
            LocateWait::GiveUp => panic!("the person is still reading"),
        }
    }
    assert_eq!(ticks, 0);
}

#[test]
fn a_refusal_ends_the_wait_at_once_and_silence_after_a_while() {
    assert_eq!(locate_wait(0, true, false), LocateWait::GiveUp);
    let mut ticks = 0;
    let mut waited = 0;
    while let LocateWait::Wait(n) = locate_wait(ticks, false, false) {
        ticks = n;
        waited += 1;
    }
    assert_eq!(waited, LOCATE_TIMEOUT_TICKS);
}
