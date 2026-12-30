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

#[cfg(not(any(windows, target_family = "wasm")))]
use std::time::Instant;
use std::time::{Duration, SystemTime};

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

/// The wall clock has to run ahead of the steady one by this much between two looks for a sleep:
/// less is a clock that was corrected.
pub const SLEEP_GAP: Duration = Duration::from_secs(2);

/// ... and by more than this part of the time between the looks: two clocks drift apart by a few
/// parts in a hundred thousand, which is seconds over some days without a look.
const DRIFT_PART: u32 = 1000;

/// The clock that only runs forward and stands still while the machine sleeps. `Instant` does so on macOS, Linux, Android and iOS. On
/// Windows it runs on in a sleep, so the time the machine was awake since it started is taken there ([`awake`]). std has neither clock for
/// wasm, where no system tells of a suspension: every moment is the same there.
#[cfg(not(any(windows, target_family = "wasm")))]
pub type Steady = Instant;
#[cfg(windows)]
pub type Steady = Duration;
#[cfg(target_family = "wasm")]
pub type Steady = ();

/// How long the machine has been awake since it started.
#[cfg(windows)]
fn awake() -> Duration {
    #[link(name = "kernel32")]
    extern "system" {
        fn QueryUnbiasedInterruptTime(time: *mut u64) -> i32;
    }
    let mut ticks = 0_u64;
    // SAFETY: the call writes one u64 to the address, which is that of a local of this function. It fails only for a null address.
    unsafe { QueryUnbiasedInterruptTime(&raw mut ticks) };
    // a tick is 100 ns
    Duration::from_micros(ticks / 10)
}

/// One moment on both clocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moment {
    /// The time of day: it runs on while the machine sleeps, and can be set.
    pub wall: SystemTime,
    /// The clock that only runs forward; it stands still in a sleep.
    pub steady: Steady,
}

impl Moment {
    /// Now.
    #[must_use]
    #[cfg(not(target_family = "wasm"))]
    pub fn now() -> Self {
        Self {
            wall: SystemTime::now(),
            #[cfg(not(windows))]
            steady: Instant::now(),
            #[cfg(windows)]
            steady: awake(),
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

    #[cfg(not(any(windows, target_family = "wasm")))]
    fn steady_until(&self, later: &Self) -> Duration {
        later.steady.saturating_duration_since(self.steady)
    }

    #[cfg(windows)]
    fn steady_until(&self, later: &Self) -> Duration {
        later.steady.saturating_sub(self.steady)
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
}

impl SuspendWatch {
    /// `cause` began. `true` when this is what suspends the app (nothing did before).
    pub fn begin(&mut self, cause: SuspendCause, now: Moment) -> bool {
        self.seen = Some(now);
        self.causes |= cause.bit();
        if self.since.is_some() {
            return false;
        }
        self.since = Some(now);
        true
    }

    /// `cause` ended. The length of the suspension when it was the last one that held.
    pub fn end(&mut self, cause: SuspendCause, now: Moment) -> Option<Duration> {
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
        self.since.map(|since| since.until(&now))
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
