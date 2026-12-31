//! The wall around the work for one visitor or one site ([`azrun::fault`]), for this program.
//!
//! A thread that works for many at once begins its work anew after a fault ([`again`]). What has no wall are the start and the end of the program and
//! the loop of [`crate::serve::serve`] with the thread that looks at the folders for it: there a panic ends the program, and it is started again.

use std::fmt::Display;

use azlin_contain::{Fault, Wall};

pub use azrun::fault::place;

const NAME: &str = "azproxy";

/// Does `work`, or says what was lost: `one connection`.
pub fn hold(wall: &Wall, lost: impl Display, work: impl FnOnce()) {
    azrun::fault::hold(NAME, wall, lost, work);
}

/// Does `work` anew after each fault, until it returns or `is_over` ([`azrun::fault::again`]).
pub fn again(lost: impl Display, is_over: &dyn Fn() -> bool, work: &mut dyn FnMut()) {
    azrun::fault::again(NAME, lost, is_over, work);
}

/// The line for the log.
pub fn say(lost: &dyn Display, fault: &Fault) {
    azrun::fault::say(NAME, lost, fault);
}
