//! The standard streams of the program, NOT locked: each read and write takes the lock for itself. A lock held for the whole run would make
//! every other thread that writes to the standard error stream (the notice `[tls]` of a weaker key exchange, which the thread of the
//! certificates of a server writes before its first request) wait for the main thread for ever, with no line anywhere.

use std::io;

/// The standard output and error streams, for the program to hand to the command line.
#[must_use]
pub fn standard_streams() -> (io::Stdout, io::Stderr) {
    (io::stdout(), io::stderr())
}

#[cfg(test)]
#[path = "streams_test.rs"]
mod tests;
