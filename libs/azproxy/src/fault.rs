//! The wall around the work for one visitor or one site ([`azrun::fault`]), for this program.
//!
//! Threads that work for many at once and have none: the keeper of the databases of a site and the three that answer from memory (`relay/service.rs`,
//! `relay/everybody.rs`), the one that sends the mails of a sign-in (`visitor/front.rs`), and the ones that accept connections. A panic there ends the
//! program, and it is started again.

use std::fmt::Display;

use azlin_contain::{Fault, Wall};

pub use azrun::fault::place;

const NAME: &str = "azproxy";

/// Does `work`, or says what was lost: `one connection`.
pub fn hold(wall: &Wall, lost: impl Display, work: impl FnOnce()) {
    azrun::fault::hold(NAME, wall, lost, work);
}

/// The line for the log.
pub fn say(lost: &dyn Display, fault: &Fault) {
    azrun::fault::say(NAME, lost, fault);
}
