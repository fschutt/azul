//! Which thread draws the window. A program that is waited for there stops the picture, the timers and the answer to a click, so
//! [`Run::run`](crate::Run::run) refuses with [`Why::OnTheWindowThread`](crate::Why::OnTheWindowThread).

use std::cell::Cell;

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
