use super::*;

fn s(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

#[test]
fn a_sleep_of_more_than_five_seconds_is_seen_once() {
    let mut watch = Watch::default();
    assert!(!watch.step(s(1000), s(10), false), "the first step has nothing to compare with");
    assert!(!watch.step(s(1002), s(12), false));
    assert!(watch.step(s(1602), s(14), false), "ten minutes on the wall, two seconds in the program");
    assert!(!watch.step(s(1604), s(16), false));
}

#[test]
fn a_busy_program_a_short_sleep_and_a_clock_set_back_are_no_sleep() {
    let mut watch = Watch::default();
    watch.step(s(1000), s(10), false);
    assert!(!watch.step(s(1060), s(70), false), "a minute of work");
    assert!(!watch.step(s(1067), s(72), false), "five seconds away");
    assert!(!watch.step(s(900), s(74), false), "the clock was set back");
}

/// Finding 13 of the review of 22 December: on Windows, and for a held app on a phone, both clocks go on, and nobody was signed out.
#[test]
fn where_the_clock_of_the_program_goes_on_a_step_that_did_not_come_is_the_sleep() {
    let s = Duration::from_secs;
    let mut watch = Watch::default();
    assert!(!watch.step(s(1000), s(10), true));
    assert!(!watch.step(s(1003), s(13), true));
    assert!(!watch.step(s(1010), s(20), true), "a step that is four seconds late");
    assert!(watch.step(s(1020), s(30), true), "seven seconds late: nobody carried it out");
    assert!(!watch.step(s(1023), s(33), true));
    // the same steps where the clock stands still in a sleep are a busy program
    let mut watch = Watch::default();
    watch.step(s(1000), s(10), false);
    assert!(!watch.step(s(1020), s(30), false));
}

#[test]
fn the_timer_of_the_window_steps_as_often_as_the_watch_expects() {
    assert_eq!(Duration::from_millis(crate::POLL_MS), STEP);
}
