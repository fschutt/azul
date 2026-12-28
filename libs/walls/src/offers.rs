//! What the kernel of this machine has for the locks. It is asked, never guessed from its version: a distribution carries more than the plain kernel,
//! and a box around us can take things away.

/// The answers of this machine. Ask once and hand it on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offers {
    pub landlock: Landlock,
    pub filter: Filter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Landlock {
    /// The version of its rules, from 1 on.
    Version(u32),
    /// The kernel was built without it, or is older than 5.13.
    NotBuilt,
    /// It is built in, and it was not switched on when the machine started.
    SwitchedOff,
    /// Somebody keeps us from asking, with this error of the system.
    Closed(i32),
}

/// The filter of system calls with a watch (Linux 5.0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    There,
    NotThere,
}

impl Offers {
    #[must_use]
    pub fn ask() -> Offers {
        Offers { landlock: crate::system::landlock(), filter: crate::system::filter() }
    }
}
