//! Which thread draws the window. A program that is waited for there stops the picture, the timers and the answer to a click, so
//! [`Run::run`](crate::Run::run) refuses with [`Why::OnTheWindowThread`](crate::Why::OnTheWindowThread) when its limit is longer than [`MOST`].

use std::{cell::Cell, time::Duration};

/// The longest limit of a program that the thread of the window waits for, for example `gsettings get` at the start.
pub const MOST: Duration = Duration::from_millis(500);

thread_local! {
    static HERE: Cell<bool> = const { Cell::new(false) };
}

/// This thread draws the window from now on. The event loop calls it once, before its first event.
pub fn mark() {
    HERE.set(true);
}

#[must_use]
pub fn is_here() -> bool {
    HERE.get()
}
