//! The few things of the system that have the same meaning on Linux, a Mac and Windows and another form on Windows: local sockets with a path, which file
//! a path is, and who may read a file. On Linux and on a Mac they are the ones of the standard library.
//!
//! **Rights on Windows.** A file there has a list and no mode. What this program makes lies in its home, and the home has a list for the service, the
//! system and the administrators that everything below it inherits. So [`fs::set_mode`] and the `mode` of a new file change nothing there: the list of the
//! home is the wall, and a program that serves looks at it before it starts ([`fs::closed_to_others`]).

pub mod fs;
#[cfg(unix)]
pub mod net {
    pub use std::os::unix::net::{UnixListener, UnixStream};

    pub use super::unix::{call_from, is_free, stdio_pair, take_open, send_open};
}
#[cfg(unix)]
mod unix;
#[cfg(windows)]
#[path = "net_windows.rs"]
pub mod net;
#[cfg(windows)]
#[path = "service_windows.rs"]
pub mod service;
