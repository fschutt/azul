//! The ways back into an account, and who is not let in by them (planning/architecture.md section 7.5,
//! section 12 E2; build unit S47).
//!
//! *Example.* Anna's only laptop burns. She has the code on her paper. With it her new laptop is in after
//! 48 hours, and no earlier. If a thief has the paper, a second owner stops him in that time.
//!
//! This crate asks the team log from outside: it signs entries with real keys, sends them, lets the time
//! pass, and looks at who may sign afterwards. What the right answer is, it takes from [`order`]: the rule
//! of the plan, written a second time in a few lines and without a look at the code of the team log.
//!
//! | module | what is in it |
//! |---|---|
//! | [`order`] | the rule: who helps, how long that waits, who stops whom |
//! | [`people`] | Anna, her devices, her paper, her contacts, with real keys |
//! | [`account`] | an account whose entries are checked twice: as the servers do it, and as a device does it that reads the log |
//! | [`world`] | a team with everybody in it, for the tests to begin from |
//!
//! The tests: `ways_back.rs` has one test for each pair of what is lost and what is left,
//! `who_can_stop_whom.rs` every pair of the order in both directions, `stories.rs` the four stories of the
//! plan, `not_a_way_in.rs` those who must stay out, and `hostile_server.rs` what a server can do that was
//! broken into.
//!
//! It is a library for tests and nobody ships it. It reads no clock and no file, and all its random bytes come
//! from a number, so each run is the same.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented,
        clippy::indexing_slicing
    )
)]
#![warn(missing_docs)]

pub mod account;
pub mod order;
pub mod people;
pub mod world;

/// Why a story could not go on. Each case has a text of its own, because it is read by the person who looks
/// at a red test.
#[derive(Clone, PartialEq, Eq)]
pub struct Fault(pub String);

impl Fault {
    /// A fault with this text.
    pub fn new(what: impl Into<String>) -> Fault {
        Fault(what.into())
    }

    /// The fault of a call that failed, with what was being done.
    pub fn at<E: core::fmt::Debug>(what: &str) -> impl FnOnce(E) -> Fault + '_ {
        move |why| Fault(format!("{what}: {why:?}"))
    }
}

/// The text as it is. A test that returns a fault prints it with `Debug`.
impl core::fmt::Debug for Fault {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A sentence that has to be true at this point of a story.
///
/// # Errors
///
/// It is not. The sentence is the fault.
pub fn check(what: &str, holds: bool) -> Result<(), Fault> {
    if holds {
        Ok(())
    } else {
        Err(Fault(format!("this should be so, and it is not: {what}")))
    }
}
