use super::*;

fn s(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

#[test]
fn a_sleep_of_more_than_five_seconds_is_seen_once() {
    let mut watch = Watch::default();
    assert!(!watch.step(s(1000), s(10)), "the first step has nothing to compare with");
    assert!(!watch.step(s(1002), s(12)));
    assert!(watch.step(s(1602), s(14)), "ten minutes on the wall, two seconds in the program");
    assert!(!watch.step(s(1604), s(16)));
}

#[test]
fn a_busy_program_a_short_sleep_and_a_clock_set_back_are_no_sleep() {
    let mut watch = Watch::default();
    watch.step(s(1000), s(10));
    assert!(!watch.step(s(1060), s(70)), "a minute of work");
    assert!(!watch.step(s(1067), s(72)), "five seconds away");
    assert!(!watch.step(s(900), s(74)), "the clock was set back");
}
