//! How long the app was out of its user's hands: the machine asleep, the screen locked or dark, the
//! app in the background of a phone.
//!
//! The platform names a beginning and an end for each of these ([`SuspendCause`]); they overlap (a
//! lid that closes locks the screen, turns it off and puts the machine to sleep), and the app is
//! back when the last of them has ended. [`SuspendWatch`] holds that together and measures the time
//! between, and it finds the sleep nobody announced: a clock that stands still while the machine
//! sleeps falls behind the wall clock ([`SuspendWatch::look`]).
//!
//! A window that lost the focus, or is minimised, is not suspended.
//!
//! Neither is a phone's app while the file picker that it opened itself covers it ([`Cover::OwnPicker`]),
//! or the browser with a sign-in that it began ([`Cover::OwnSignIn`]),
//! for [`MOST_HELD`] at most and while the screen is on: a person who looks for a file is at the app.

#[cfg(not(target_family = "wasm"))]
use std::time::Instant;
use std::time::{Duration, SystemTime};

use super::away::MOST_HELD;

/// What keeps the app from its user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuspendCause {
    /// The machine sleeps.
    Sleep,
    /// The screen is locked, or the session was switched away from.
    Lock,
    /// The displays are off.
    ScreensOff,
    /// A phone's app is not on the screen.
    Background,
}

impl SuspendCause {
    const fn bit(self) -> u8 {
        match self {
            Self::Sleep => 1,
            Self::Lock => 2,
            Self::ScreensOff => 4,
            Self::Background => 8,
        }
    }
}

/// What is on the screen of a phone in the place of the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cover {
    /// The system's file picker, which the app opened and which has not answered yet.
    OwnPicker,
    /// The browser, where the app began a sign-in whose answer it waits for.
    OwnSignIn,
    /// Another app, the home screen, the lock screen.
    AnythingElse,
}

/// The wall clock has to run ahead of the steady one by this much between two looks for a sleep:
/// less is a clock that was corrected.
pub const SLEEP_GAP: Duration = Duration::from_secs(2);

/// ... and by more than this part of the time between the looks: two clocks drift apart by a few
/// parts in a hundred thousand, which is seconds over some days without a look.
const DRIFT_PART: u32 = 1000;

/// The clock that only runs forward. std has neither clock for wasm, where no system tells of a suspension: every moment is the same there.
#[cfg(not(target_family = "wasm"))]
pub type Steady = Instant;
#[cfg(target_family = "wasm")]
pub type Steady = ();

/// One moment on both clocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moment {
    /// The time of day: it runs on while the machine sleeps, and can be set.
    pub wall: SystemTime,
    /// The clock that only runs forward; it stands still in a sleep (macOS, Linux, Android, iOS).
    pub steady: Steady,
}

impl Moment {
    /// Now.
    #[must_use]
    #[cfg(not(target_family = "wasm"))]
    pub fn now() -> Self {
        Self {
            wall: SystemTime::now(),
            steady: Instant::now(),
        }
    }

    /// Now.
    #[must_use]
    #[cfg(target_family = "wasm")]
    pub fn now() -> Self {
        Self {
            wall: SystemTime::UNIX_EPOCH,
            steady: (),
        }
    }

    #[cfg(not(target_family = "wasm"))]
    fn steady_until(&self, later: &Self) -> Duration {
        later.steady.saturating_duration_since(self.steady)
    }

    #[cfg(target_family = "wasm")]
    fn steady_until(&self, _later: &Self) -> Duration {
        Duration::ZERO
    }

    /// The time from here to `later`: what the wall clock says, which knows of a sleep, and never
    /// less than the steady clock measured (the wall clock may have been set back).
    #[must_use]
    pub fn until(&self, later: &Self) -> Duration {
        later
            .wall
            .duration_since(self.wall)
            .unwrap_or_default()
            .max(self.steady_until(later))
    }

    /// The sleep between here and `later` that the steady clock did not see, if there was one.
    #[must_use]
    pub fn sleep_until(&self, later: &Self) -> Option<Duration> {
        let steady = self.steady_until(later);
        let gap = self.until(later).saturating_sub(steady);
        (gap >= SLEEP_GAP && gap > steady / DRIFT_PART).then_some(gap)
    }
}

/// The suspension of one app: what keeps it from its user now, and since when.
#[derive(Debug, Default)]
pub struct SuspendWatch {
    causes: u8,
    since: Option<Moment>,
    seen: Option<Moment>,
    /// Since when a picker of the app's own covers it: no suspension, unless it lasts too long.
    held: Option<Moment>,
    /// The screen went dark and the app has not come back to it since.
    dark: bool,
}

impl SuspendWatch {
    /// `cause` began. `true` when this is what suspends the app (nothing did before). A picker of the
    /// app's own holds nothing back any more then: from here on it is a suspension until the app is
    /// on the screen again.
    pub fn begin(&mut self, cause: SuspendCause, now: Moment) -> bool {
        self.seen = Some(now);
        self.causes |= cause.bit();
        if self.held.take().is_some() {
            self.causes |= SuspendCause::Background.bit();
        }
        if self.since.is_some() {
            return false;
        }
        self.since = Some(now);
        true
    }

    /// The app left the screen of a phone behind a picker that it opened itself. Its end is that of
    /// [`SuspendCause::Background`]. `true` when this suspends the app all the same: the screen is
    /// off already.
    pub fn own_picker_covers(&mut self, now: Moment) -> bool {
        if self.dark || self.since.is_some() {
            return self.begin(SuspendCause::Background, now);
        }
        self.seen = Some(now);
        self.held = Some(now);
        false
    }

    /// The screen of a phone went dark. Told only for the picker: without one the app that leaves the
    /// screen is suspended anyway. `true` when this is what suspends the app.
    ///
    /// It can be told a moment before the app hears that it left the screen: kept until it is back.
    pub fn screen_went_off(&mut self, now: Moment) -> bool {
        self.dark = true;
        self.held.is_some() && self.begin(SuspendCause::Background, now)
    }

    /// Since when the app is suspended although its own picker covers it: the picker is open for more
    /// than [`MOST_HELD`], or the machine slept since the last look, so the phone was put away.
    fn picker_counts_since(&self, now: Moment) -> Option<Moment> {
        let slept = self
            .seen
            .is_some_and(|seen| seen.sleep_until(&now).is_some());
        self.held
            .filter(|held| slept || held.until(&now) > MOST_HELD)
    }

    /// The picker keeps the suspension back no longer: it began when the picker covered the app.
    /// Asked before [`Self::look`], which moves the last look on. `true` when this is what suspends
    /// the app (nothing did before).
    pub fn picker_is_no_excuse(&mut self, now: Moment) -> bool {
        let Some(since) = self.picker_counts_since(now) else {
            return false;
        };
        self.held = None;
        self.causes |= SuspendCause::Background.bit();
        self.since.replace(since).is_none()
    }

    /// `cause` ended. The length of the suspension when it was the last one that held.
    pub fn end(&mut self, cause: SuspendCause, now: Moment) -> Option<Duration> {
        if cause == SuspendCause::Background {
            let since = self.picker_counts_since(now);
            self.held = None;
            self.dark = false;
            self.since = since.or(self.since);
        }
        self.seen = Some(now);
        self.causes &= !cause.bit();
        if self.causes != 0 {
            return None;
        }
        self.since.take().map(|since| since.until(&now))
    }

    /// The user is at the app (a key, a click): nothing holds any more, whatever the platform did
    /// not say. Some lock screens tell of the lock and never of the unlock.
    pub fn user_is_here(&mut self, now: Moment) -> Option<Duration> {
        self.causes = 0;
        self.held = None;
        self.dark = false;
        self.seen = Some(now);
        self.since.take().map(|since| since.until(&now))
    }

    /// A look at both clocks, from every turn of the event loop and before every frame. A sleep
    /// nobody announced, or whose end has not been announced yet, is over once the app runs again:
    /// the length of the suspension that ended with it.
    pub fn look(&mut self, now: Moment) -> Option<Duration> {
        let gap = self.seen.replace(now)?.sleep_until(&now)?;
        if self.since.is_none() {
            return Some(gap);
        }
        self.end(SuspendCause::Sleep, now)
    }

    /// How long the app has been suspended by now, `None` while it is not.
    #[must_use]
    pub fn lasting(&self, now: Moment) -> Option<Duration> {
        self.since
            .or_else(|| self.picker_counts_since(now))
            .map(|since| since.until(&now))
    }
}

/// `d` in whole milliseconds, at most `u64::MAX`.
#[must_use]
pub fn whole_ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
#[path = "suspend_test.rs"]
mod suspend_test;
