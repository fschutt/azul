use std::time::{Duration, Instant, SystemTime};

use super::*;

/// A pair of clocks a test moves by hand.
struct Clocks(Moment);

impl Clocks {
    fn new() -> Self {
        Self(Moment {
            wall: SystemTime::now(),
            steady: Instant::now(),
        })
    }

    /// The machine runs for `s` seconds.
    fn run(&mut self, s: u64) -> Moment {
        self.0.wall += Duration::from_secs(s);
        self.0.steady += Duration::from_secs(s);
        self.0
    }

    /// The machine sleeps for `s` seconds: the steady clock stands still.
    fn sleep(&mut self, s: u64) -> Moment {
        self.0.wall += Duration::from_secs(s);
        self.0
    }
}

const fn secs(s: u64) -> Option<Duration> {
    Some(Duration::from_secs(s))
}

#[test]
fn a_lock_lasts_from_its_beginning_to_its_end() {
    let mut c = Clocks::new();
    let mut w = SuspendWatch::default();
    assert!(w.begin(SuspendCause::Lock, c.run(1)), "the lock suspends the app");
    let after = c.run(7);
    assert_eq!(w.lasting(after), secs(7));
    assert_eq!(w.end(SuspendCause::Lock, c.run(3)), secs(10));
    assert_eq!(w.lasting(c.run(1)), None);
    assert_eq!(w.end(SuspendCause::Lock, c.run(1)), None, "an end without a beginning is nothing");
}

/// A lid that closes: locked, dark, asleep; awake, lit, and only then unlocked.
#[test]
fn overlapping_causes_are_one_suspension_until_the_last_ends() {
    let mut c = Clocks::new();
    let mut w = SuspendWatch::default();
    assert!(w.begin(SuspendCause::Lock, c.run(1)));
    assert!(!w.begin(SuspendCause::ScreensOff, c.run(1)), "suspended already");
    assert!(!w.begin(SuspendCause::Sleep, c.run(1)));
    let _ = c.sleep(3600);
    assert_eq!(w.look(c.0), None, "awake, but the lock still holds");
    assert_eq!(w.end(SuspendCause::Sleep, c.run(1)), None);
    assert_eq!(w.end(SuspendCause::ScreensOff, c.run(1)), None);
    assert_eq!(w.end(SuspendCause::Lock, c.run(5)), secs(3609));
}

#[test]
fn a_sleep_nobody_announced_is_found_by_the_clocks() {
    let mut c = Clocks::new();
    let mut w = SuspendWatch::default();
    assert_eq!(w.look(c.0), None, "the first look has nothing to compare");
    assert_eq!(w.look(c.run(600)), None, "an idle app that ran is not suspended");
    assert_eq!(w.look(c.sleep(90)), secs(90));
    assert_eq!(w.look(c.run(1)), None, "found once");
}

/// The frame after the wake can be earlier than the platform's word of it.
#[test]
fn an_announced_sleep_ends_with_the_first_look_after_it() {
    let mut c = Clocks::new();
    let mut w = SuspendWatch::default();
    assert!(w.begin(SuspendCause::Sleep, c.run(1)));
    assert_eq!(w.look(c.sleep(30)), secs(30));
    assert_eq!(w.end(SuspendCause::Sleep, c.run(1)), None, "the late word ends nothing twice");
}

#[test]
fn a_corrected_or_drifting_clock_is_no_sleep() {
    let mut c = Clocks::new();
    let mut w = SuspendWatch::default();
    let _ = w.look(c.0);
    assert_eq!(w.look(c.sleep(1)), None, "a second is a correction");
    c.0.wall -= Duration::from_secs(7200);
    assert_eq!(w.look(c.0), None, "a clock set back");
    // four days without a look, and three seconds apart after them
    let _ = c.run(4 * 86400);
    assert_eq!(w.look(c.sleep(3)), None, "drift");
}

#[test]
fn a_clock_set_back_during_a_lock_does_not_shorten_it() {
    let mut c = Clocks::new();
    let mut w = SuspendWatch::default();
    assert!(w.begin(SuspendCause::Lock, c.0));
    let _ = c.run(20);
    c.0.wall -= Duration::from_secs(3600);
    assert_eq!(w.end(SuspendCause::Lock, c.0), secs(20));
}

#[test]
fn a_user_at_the_app_ends_every_cause() {
    let mut c = Clocks::new();
    let mut w = SuspendWatch::default();
    assert_eq!(w.user_is_here(c.0), None, "nothing to end");
    assert!(w.begin(SuspendCause::Lock, c.0));
    assert!(!w.begin(SuspendCause::ScreensOff, c.0));
    assert_eq!(w.user_is_here(c.run(8)), secs(8));
    assert!(w.begin(SuspendCause::Lock, c.run(1)), "the next lock suspends it again");
}

/// The person looks for a file for longer than an app lets them be away: they are not signed out for it.
#[test]
fn a_picker_of_the_apps_own_is_no_suspension() {
    let mut c = Clocks::new();
    let mut w = SuspendWatch::default();
    assert!(!w.own_picker_covers(c.run(1)));
    assert_eq!(w.lasting(c.run(60)), None);
    assert!(!w.picker_is_no_excuse(c.0));
    assert_eq!(
        w.end(SuspendCause::Background, c.run(60)),
        None,
        "120 seconds sharp"
    );
    assert!(
        w.begin(SuspendCause::Background, c.run(1)),
        "the next time it is another app"
    );
    assert_eq!(w.end(SuspendCause::Background, c.run(6)), secs(6));
}

#[test]
fn a_picker_that_is_open_for_too_long_counts_from_its_beginning() {
    // nobody looked meanwhile: the loop of a phone's app stands still off the screen
    let mut c = Clocks::new();
    let mut w = SuspendWatch::default();
    assert!(!w.own_picker_covers(c.run(1)));
    assert_eq!(w.lasting(c.run(121)), secs(121));
    assert_eq!(w.end(SuspendCause::Background, c.0), secs(121));

    // the loop runs on, with a service of the app
    let mut w = SuspendWatch::default();
    assert!(!w.own_picker_covers(c.run(1)));
    assert!(
        w.picker_is_no_excuse(c.run(121)),
        "suspended from here on, and told once"
    );
    assert!(!w.picker_is_no_excuse(c.run(1)));
    assert_eq!(w.end(SuspendCause::Background, c.run(1)), secs(123));
}

/// The phone is put away with the picker open.
#[test]
fn a_lock_or_a_sleep_behind_a_picker_counts_at_once() {
    let mut c = Clocks::new();
    let mut w = SuspendWatch::default();
    assert!(!w.own_picker_covers(c.run(1)));
    assert!(w.begin(SuspendCause::Lock, c.run(10)));
    assert_eq!(w.lasting(c.run(6)), secs(6));
    assert_eq!(
        w.end(SuspendCause::Lock, c.0),
        None,
        "not on the screen yet"
    );
    assert_eq!(w.end(SuspendCause::Background, c.run(1)), secs(7));

    let mut w = SuspendWatch::default();
    assert!(!w.own_picker_covers(c.run(1)));
    c.sleep(30);
    assert_eq!(w.end(SuspendCause::Background, c.run(1)), secs(31));
}

/// Away already when the picker comes: that absence goes on.
#[test]
fn a_picker_ends_no_suspension_that_holds() {
    let mut c = Clocks::new();
    let mut w = SuspendWatch::default();
    assert!(w.begin(SuspendCause::Lock, c.run(1)));
    assert!(!w.own_picker_covers(c.run(1)));
    assert_eq!(
        w.end(SuspendCause::Lock, c.run(1)),
        None,
        "still off the screen"
    );
    assert_eq!(w.end(SuspendCause::Background, c.run(5)), secs(7));
}

/// The loop of an app with a background service turns behind the picker, and sees the sleep before the return does.
#[test]
fn a_sleep_that_a_look_finds_behind_a_picker_counts_from_the_picker_on() {
    let mut c = Clocks::new();
    let mut w = SuspendWatch::default();
    assert!(!w.own_picker_covers(c.run(1)));
    c.run(20);
    assert!(!w.picker_is_no_excuse(c.0));
    assert_eq!(w.look(c.0), None);
    c.sleep(3);
    assert!(w.picker_is_no_excuse(c.0));
    assert_eq!(w.look(c.0), None, "still off the screen");
    assert_eq!(w.end(SuspendCause::Background, c.run(10)), secs(33));
}
