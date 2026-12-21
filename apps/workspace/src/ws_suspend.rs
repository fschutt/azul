//! Whether the computer slept, or the app was held, for more than [`MOST_AWAY`]: then the person may have left it, and the
//! window signs out. A window without the cursor is not that: the app runs on.
//!
//! The timer asks twice at every step: what the clock on the wall says, and how long the program ran. The second one stands
//! still while the computer sleeps, so the difference is the time it was away. A step that comes late because the program was
//! busy has no difference.

use std::time::Duration;

/// The longest time away that keeps the person signed in.
pub(crate) const MOST_AWAY: Duration = Duration::from_secs(5);

/// The two clocks at the last step of the timer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Watch {
    last: Option<(Duration, Duration)>,
}

impl Watch {
    /// One step: the time since 1970, and the time the program has run. Answers whether it was away for more than
    /// [`MOST_AWAY`] since the step before.
    pub(crate) fn step(&mut self, wall: Duration, running: Duration) -> bool {
        let before = self.last.replace((wall, running));
        before.is_some_and(|(then_wall, then_running)| wall.saturating_sub(then_wall).saturating_sub(running.saturating_sub(then_running)) > MOST_AWAY)
    }
}

#[cfg(test)]
#[path = "ws_suspend_test.rs"]
mod ws_suspend_test;
