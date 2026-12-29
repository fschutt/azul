use super::*;

fn s(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

#[test]
fn a_sleep_of_more_than_five_seconds_is_seen_once() {
    let mut watch = Watch::default();
    assert_eq!(watch.step(s(1000), s(10), false), Since::Ran, "the first step has nothing to compare with");
    assert_eq!(watch.step(s(1002), s(12), false), Since::Ran);
    assert_eq!(watch.step(s(1602), s(14), false), Since::Slept, "ten minutes on the wall, two seconds in the program");
    assert_eq!(watch.step(s(1604), s(16), false), Since::Ran);
}

#[test]
fn a_busy_program_a_short_sleep_and_a_clock_set_back_are_no_sleep() {
    let mut watch = Watch::default();
    let _the_first = watch.step(s(1000), s(10), false);
    assert_eq!(watch.step(s(1060), s(70), false), Since::Ran, "a minute of work");
    assert_eq!(watch.step(s(1067), s(72), false), Since::Ran, "five seconds away");
    assert_eq!(watch.step(s(900), s(74), false), Since::Ran, "the clock was set back");
}

/// Finding 13 of the review of 22 December: on Windows, and for a held app on a phone, both clocks go on, and nobody was signed out.
#[test]
fn where_the_clock_of_the_program_goes_on_a_step_that_did_not_come_is_the_sleep() {
    let s = Duration::from_secs;
    let mut watch = Watch::default();
    assert_eq!(watch.step(s(1000), s(10), true), Since::Ran);
    assert_eq!(watch.step(s(1003), s(13), true), Since::Ran);
    assert_eq!(watch.step(s(1010), s(20), true), Since::Ran, "a step that is four seconds late");
    assert_eq!(watch.step(s(1020), s(30), true), Since::Slept, "seven seconds late: nobody carried it out");
    assert_eq!(watch.step(s(1023), s(33), true), Since::Ran);
    // the same steps where the clock stands still in a sleep are a busy program
    let mut watch = Watch::default();
    let _the_first = watch.step(s(1000), s(10), false);
    assert_eq!(watch.step(s(1020), s(30), false), Since::Ran);
}

#[test]
fn the_timer_of_the_window_steps_as_often_as_the_watch_expects() {
    assert_eq!(Duration::from_millis(crate::POLL_MS), STEP);
}

/// Android's file picker stops the app, and its timer with it: the step after half a minute of looking for a file is no sleep.
#[test]
fn the_step_after_androids_file_picker_is_no_absence_and_a_sleep_is() {
    let at = Duration::from_secs;
    let mut watch = Watch::default();
    assert_eq!(
        watch.step(at(1000), at(10), late_step_counts("android")),
        Since::Ran
    );
    assert_eq!(
        watch.step(at(1030), at(40), late_step_counts("android")),
        Since::Ran
    );
    assert_eq!(
        watch.step(at(1060), at(41), late_step_counts("android")),
        Since::Slept
    );
    for os in ["windows", "ios"] {
        let mut watch = Watch::default();
        assert_eq!(
            watch.step(at(1000), at(10), late_step_counts(os)),
            Since::Ran
        );
        assert_eq!(
            watch.step(at(1030), at(40), late_step_counts(os)),
            Since::Slept,
            "{os}"
        );
    }
}
