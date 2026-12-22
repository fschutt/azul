//! When the loop of an app turns that is not on the screen. No clock and no window: the times come from outside, ms.
//!
//! Without a background service the loop sleeps until something wakes it (a network thread with an answer). With one:
//!
//! - A CHECK is a moment the system gave the app: an alarm rang, and the phone's processor is kept awake for it. The app
//!   hears `LifecycleEvent::CheckNow`, its timers and threads run as on the screen, and when none of the threads it
//!   started since ran and no answer was on its way for [`QUIET_CHECK_MS`] the phone may sleep again, at the latest
//!   after [`CHECK_MS`].
//! - Between two checks a `Keepalive` turns its timers slowly. They cost nothing while the phone sleeps: a sleeping
//!   processor counts no timer. News on one of its connections wakes the phone for a moment: a short check of its own
//!   ([`OffScreen::news`]) holds it awake until the app has followed it up.

use core::time::Duration;

use azul_core::task::ThreadId;

/// The longest a check may take. Android ends the broadcast that started it, and the app with it, after 60 s.
pub const CHECK_MS: u64 = 40_000;
/// How long nothing may run before a check is over, also at its beginning: the app's timers start the next thread at
/// their next turn, a mail app one for each account.
pub const QUIET_CHECK_MS: u64 = 5_000;
/// The same after news: the app is awake already, its clock turns every two seconds at the slowest.
pub const QUIET_NEWS_MS: u64 = 2_500;
/// The slowest and the fastest a loop turns during a check.
const AWAKE_MS: (u64, u64) = (50, 1_000);
/// The fastest and the slowest a `Keepalive` turns between two checks.
const QUIET_MS: (u64, u64) = (5_000, 60_000);

/// The loop of an app that is not on the screen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OffScreen {
    /// The app asked for a `Keepalive`.
    pub keepalive: bool,
    /// The check that runs.
    check: Option<Check>,
    /// The last check ran out of time with work left: the next one goes on with it (its [`Check::newest`]).
    unfinished: Option<ThreadId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Check {
    since: u64,
    /// When a thread of it was last seen running.
    busy_at: u64,
    /// How long nothing may run before it is over.
    quiet: u64,
    /// The app's threads have higher numbers from here on. An older one is no work of the check: it may wait for a server
    /// as long as the app runs.
    newest: ThreadId,
}

impl OffScreen {
    /// The system gave the app a moment. One that comes while another lasts prolongs nothing; news that are being followed up
    /// become one.
    pub fn start_check(&mut self, now: u64, newest: ThreadId) {
        let newest = self.unfinished.take().unwrap_or(newest);
        if self.check.is_none_or(|check| check.quiet != QUIET_CHECK_MS) {
            self.check = Some(Check { since: now, busy_at: now, quiet: QUIET_CHECK_MS, newest });
        }
    }

    /// Something woke the loop. Answers whether the shell has to keep the phone awake for it: the app runs on, and no check
    /// keeps it awake already.
    pub fn news(&mut self, now: u64, newest: ThreadId) -> bool {
        let holds = self.keepalive && self.check.is_none();
        if holds {
            self.check = Some(Check { since: now, busy_at: now, quiet: QUIET_NEWS_MS, newest });
        }
        holds
    }

    /// The check is over, when it is: for a while none of the threads that are `running` began in it and nothing was asked for
    /// that is `answered` soon, or its time is up. Answers `true` once; the shell then lets the phone sleep.
    pub fn check_ended(&mut self, now: u64, running: impl IntoIterator<Item = ThreadId>, answered: bool) -> bool {
        let Some(check) = self.check.as_mut() else {
            return false;
        };
        let works = running.into_iter().any(|thread| thread > check.newest);
        if works || answered {
            check.busy_at = now;
        }
        let late = now.saturating_sub(check.since) >= CHECK_MS;
        let over = late || now.saturating_sub(check.busy_at) >= check.quiet;
        if over {
            self.unfinished = (late && works).then_some(check.newest);
        }
        if over {
            self.check = None;
        }
        over
    }

    /// The app is on the screen again.
    pub fn end_check(&mut self) -> bool {
        self.unfinished = None;
        self.check.take().is_some()
    }

    /// How long the loop may wait for an event. `None`: until one comes. `next_timer`: ms until the app's next timer is due.
    #[must_use]
    pub fn wait(&self, next_timer: Option<u64>) -> Option<Duration> {
        let (shortest, longest) = if self.check.is_some() {
            AWAKE_MS
        } else if self.keepalive {
            QUIET_MS
        } else {
            return None;
        };
        Some(Duration::from_millis(next_timer.unwrap_or(longest).clamp(shortest, longest)))
    }
}

#[cfg(test)]
#[path = "off_screen_test.rs"]
mod tests;
