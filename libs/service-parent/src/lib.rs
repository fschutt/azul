//! The process above a service. A program that has to keep running calls [`begin`] first thing in `main`, before it starts a thread or opens
//! a file. What it gets back says which of the two processes it is:
//!
//! - [`Part::Service`]: the service. It goes on as if nobody had asked.
//! - [`Part::Over`]: this was the process above, and the service has ended for good. The program ends with that code.
//!
//! The process above starts the program's own file again with the same arguments, waits for it, and starts it again when it crashed. It passes
//! signals on, starts no thread, opens nothing and reads nothing from outside, so what brings the service down has nothing to hold on to here.
//!
//! **Its own file again, and not a bare fork.** Windows has no fork. On macOS a library of the system that is used after a fork without a new
//! program ends the process. A child that was only forked has the same addresses after every crash, so somebody who may crash it often can find
//! them out one by one. A new start has new ones.
//!
//! **Under a manager there is no such process.** systemd and launchd start a service again themselves, and the units of these programs ask for
//! it. A second process between them and the service would hide its crashes from `NRestarts` (an update counts them to find out that a new
//! version is bad), and the watchdog of systemd takes the word of the main process alone. Whether a manager started this process is read from
//! what it says about this very process ([`above`]) and from no setting.
//!
//! A service whose process above is killed ends too: on Linux by a signal of the kernel, elsewhere within a second.
//!
//! Beside it stands what azci and azrun both need for a program in the engine: its time zone ([`GUEST_ZONE`]) and its variables ([`guest`]).

#![deny(unsafe_code)]

mod above;
pub mod guest;
mod keep;
mod signals;

use std::{ffi::OsString, path::PathBuf};

pub use above::{above, Above, Facts};
pub use keep::{Ended, Keeping, Next, MOST_IN_A_ROW, PAUSES, QUIET, STOOD};
pub use signals::{signal_name, signal_text};

/// Tells the service the number of the process above it. The service takes it out of its environment at once, so no program that it starts gets it.
pub const VARIABLE: &str = "AZLIN_SERVICE_PARENT";

/// The time zone for the engine process of azci and azrun, which runs jobs and sites. V8 takes its zone from this process, so with UTC
/// `new Date().getHours()` gives the same hour on a server in Berlin and on one in New York. A job can still set `TZ` for its own programs.
pub const GUEST_ZONE: (&str, &str) = ("TZ", "UTC");

/// The code of a service that finds the process above it gone before it began.
pub const PARENT_GONE: i32 = 71;

/// Which of the two processes this is.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Service,
    /// The service has ended for good; the program ends with this code.
    Over(i32),
}

/// What is started again.
#[derive(Clone, Debug)]
pub struct Service {
    /// The name in the lines of the process above: `azproxy`.
    pub name: &'static str,
    pub program: PathBuf,
    /// All arguments, the name of the program first.
    pub args: Vec<OsString>,
    /// The exit codes with which the service asks for a new start.
    pub again: &'static [i32],
}

/// Call this first in `main` for the words that keep running. `again` are the exit codes with which the service asks for a new start.
pub fn begin(name: &'static str, again: &'static [i32]) -> Part {
    if let Some(parent) = std::env::var_os(VARIABLE) {
        std::env::remove_var(VARIABLE);
        signals::unblock();
        return match parent.to_str().and_then(|text| text.parse().ok()).is_some_and(signals::end_with) {
            true => Part::Service,
            false => {
                keep::say(name, "the process that started this service is gone");
                Part::Over(PARENT_GONE)
            }
        };
    }
    match above(&Facts::here()) {
        Above::Manager => Part::Service,
        Above::Nobody => match std::env::current_exe() {
            Ok(program) => Part::Over(keep::keep(&Service { name, program, args: std::env::args_os().collect(), again })),
            // The service itself is worth more than the process above it.
            Err(error) => {
                keep::say(name, &format!("the file of this program is not known ({error}): nobody starts the service again after a crash"));
                Part::Service
            }
        },
    }
}
