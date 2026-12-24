//! A panic in the work for one visitor or one site: it costs that work, and the log says where the program has the fault. A panic anywhere else ends
//! the program ([`azlin_contain::others_end_the_program`]), and what is above it starts it again. The proxy (libs/azproxy) uses this too.

use std::{fmt::Display, io::Write as _};

use azlin_contain::{Fault, Wall};

/// From here on a panic outside of every wall ends the program `name`. Called first thing in `main` of a program that keeps running.
pub fn others_end(name: &str) {
    azlin_contain::others_end_the_program();
    // The release profile of the workspace aborts, and then no wall holds. The scripts that build the programs for servers look for this sentence.
    #[cfg(all(panic = "abort", not(debug_assertions)))]
    {
        // drop: nobody reads the log, and the program works all the same
        let _ = writeln!(std::io::stderr(), "{name}: this build ends as a whole at a fault in one request: build it with CARGO_PROFILE_RELEASE_PANIC=unwind");
    }
    #[cfg(not(all(panic = "abort", not(debug_assertions))))]
    let _ = name;
}

/// Does `work` of the program `name`, or says what was lost: `one connection`.
pub fn hold(name: &str, wall: &Wall, lost: impl Display, work: impl FnOnce()) {
    if let Err(fault) = wall.hold(work) {
        say(name, &lost, &fault);
    }
}

/// The line for the log.
pub fn say(name: &str, lost: &dyn Display, fault: &Fault) {
    // drop: not `eprintln!`, which panics when nobody reads the standard error any more
    let _ = writeln!(std::io::stderr(), "{name}: a fault of this program ended {lost}, and nothing else: {}", place(fault));
}

/// Where the fault is: `server.rs:120`.
#[must_use]
pub fn place(fault: &Fault) -> String {
    match fault {
        Fault::Panicked(place) => place.clone(),
        Fault::Declined | Fault::Full => fault.to_string(),
    }
}

#[cfg(test)]
#[path = "fault_test.rs"]
mod tests;
