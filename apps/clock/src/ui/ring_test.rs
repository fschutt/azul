//! What rings, and with which sound. No window.

use super::*;

#[test]
fn a_silent_alarm_does_not_mute_the_next_one() {
    assert_eq!(audible(&[]), None);
    assert_eq!(audible(&[Sound::Silent]), Some(Sound::Silent));
    assert_eq!(audible(&[Sound::Silent, Sound::Chime]), Some(Sound::Chime));
    assert_eq!(audible(&[Sound::Beep, Sound::Chime]), Some(Sound::Beep));
}

#[test]
fn a_timer_that_ended_long_ago_does_not_ring() {
    let mut timer = CountdownTimer::new("t", "", 60_000);
    timer.start(0);
    assert!(timer.tick(60_000));
    assert!(!timer_is_stale(&timer, 60_000));
    assert!(!timer_is_stale(&timer, 60_000 + LATE_RING_MINUTES * 60_000));
    assert!(timer_is_stale(&timer, 60_001 + LATE_RING_MINUTES * 60_000));
}
