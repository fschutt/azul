//! Whether the computer slept, or the app was held, for more than [`MOST_AWAY`]: then the person may have left it, and the
//! window locks (`ws_lock`). It locks after the same time behind another program too, which these clocks do not see: the app runs on
//! there, and the window hears of it by its focus (`azul_appkit::away`).
//!
//! The system tells of most of it, a locked screen too (`azul_appkit::suspend`, in the window's layout). This is the second look,
//! for a sleep nobody told of.
//!
//! The timer asks twice at every step: what the clock on the wall says, and how long the program ran. On a Mac and on Linux the
//! second one stands still while the computer sleeps, on Android too, so the difference is the time it was away, and a step that comes
//! late because
//! the program was busy has no difference.
//!
//! On Windows the second clock goes on during the sleep (`QueryPerformanceCounter`), and on an iPhone an app that is held while the
//! phone is awake has both clocks running. There the steps themselves are the clock: they come every [`STEP`], and one that is more
//! than [`MOST_AWAY`] late was not carried out by anybody. Every action of the person is a step too, so that the first press after
//! the sleep is refused and not only the next tick.
//!
//! Not on Android: the timer stands still there behind the file picker that the app opened itself, and a late step would sign out the
//! person who looks for a file. The system tells reliably when it stops the app, and `azul_appkit::suspend` knows the picker.

use std::time::Duration;

/// The longest time away that keeps the person signed in: asleep, behind a locked screen, behind another program.
pub(crate) const MOST_AWAY: Duration = Duration::from_secs(5);

/// How often the timer of the window steps.
pub(crate) const STEP: Duration = Duration::from_secs(3);

/// Whether a late step alone is an absence: the clock of a running program goes on while it is held or the computer sleeps, and
/// nothing else is sure to tell.
pub(crate) const RUNS_ON: bool = late_step_counts(std::env::consts::OS);

/// [`RUNS_ON`] for the system `os` (`std::env::consts::OS`).
const fn late_step_counts(os: &str) -> bool {
    matches!(os.as_bytes(), b"windows" | b"ios")
}

/// What a step of the timer finds out about the time since the step before it.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Since {
    /// The program ran, or was away for no longer than [`MOST_AWAY`].
    Ran,
    /// It was away for longer: the computer slept, or the program was held.
    Slept,
}

/// The two clocks at the last step of the timer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Watch {
    last: Option<(Duration, Duration)>,
}

impl Watch {
    /// One step: the time since 1970, the time the program has run, and whether that clock goes on in a sleep ([`RUNS_ON`]).
    pub(crate) fn step(&mut self, wall: Duration, running: Duration, runs_on: bool) -> Since {
        let Some((then_wall, then_running)) = self.last.replace((wall, running)) else { return Since::Ran };
        let passed = wall.saturating_sub(then_wall);
        let ran = running.saturating_sub(then_running);
        if passed.saturating_sub(ran) > MOST_AWAY || (runs_on && passed > STEP + MOST_AWAY) {
            Since::Slept
        } else {
            Since::Ran
        }
    }
}

#[cfg(test)]
#[path = "ws_suspend_test.rs"]
mod ws_suspend_test;
