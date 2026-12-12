//! How many quick buttons a phone's rail holds (plain Rust, tested without libazul). The rail stands in the thumb's reach, so its room is
//! the window's height, not the number of things an app could put in it: a button is 48 dp, the status slot and the toggle take 144 dp, and
//! the quick group may fill 42 % of the window at most. Written out: `slots = clamp(floor((0.42 * height - 144) / 48), 0, 6)`.
//!
//! [`quick_budget`] is that rule as a fixed table of heights, so the layout can ask six recorded questions ("is the window at least this
//! high?") and rebuild when a resize crosses one. A button the budget has no room for is dropped from the TOP of the list: the list puts the
//! most used button last, nearest the thumb ([`fit`]). [`RailNote`] says once when the number left out changes.

use std::cell::Cell;

/// The height in dp from which the rail holds 1, 2, 3, 4, 5 and 6 quick buttons: the heights of the rule above, in whole dp rounded down. A
/// Pixel 8 is 914.3 dp high, the 914 of the fifth step.
pub const QUICK_STEPS_DP: [f32; 6] = [457.0, 571.0, 685.0, 800.0, 914.0, 1028.0];

/// The most quick buttons any window holds.
pub const QUICK_MOST: usize = QUICK_STEPS_DP.len();

/// How many quick buttons a window `height` dp high holds.
#[must_use]
pub fn quick_budget(height: f32) -> usize {
    QUICK_STEPS_DP.iter().take_while(|from| height >= **from).count()
}

/// How many quick buttons a window holds when `shorter[i]` says whether it is lower than `QUICK_STEPS_DP[i]`: what the recorded queries of a
/// layout answer. A step the window is lower than ends the count, as in [`quick_budget`].
#[must_use]
pub fn quick_budget_from_queries(shorter: [bool; QUICK_MOST]) -> usize {
    shorter.iter().take_while(|shorter| !**shorter).count()
}

/// The part of `items` the rail shows when `fixed` buttons of the app's own stand in it whatever the height is and the window holds `budget`
/// in all: the LAST `budget - fixed` items (the first are dropped). All of them when they fit.
#[must_use]
pub fn fit<T>(items: &[T], fixed: usize, budget: usize) -> &[T] {
    let room = budget.saturating_sub(fixed);
    &items[items.len().saturating_sub(room)..]
}

/// What a rail with `count` quick buttons, `fixed` of them the app's own, leaves out in a window that holds `budget`.
#[must_use]
pub const fn left_out(count: usize, fixed: usize, budget: usize) -> usize {
    count.saturating_sub(fixed).saturating_sub(budget.saturating_sub(fixed))
}

/// Remembers how many buttons the rail left out the last time, so the line that says it is printed once per change and not once per frame.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RailNote {
    last: Cell<usize>,
}

impl RailNote {
    /// Whether `left_out` is a number the note has not seen yet and is more than nothing: the caller prints its line when this is true.
    #[must_use]
    pub fn changed(&self, left_out: usize) -> bool {
        self.last.replace(left_out) != left_out && left_out > 0
    }
}

#[cfg(test)]
#[path = "rail_budget_rules_test.rs"]
mod rail_budget_rules_test;
