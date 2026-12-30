//! The time that a metadata group can trust (planning/architecture.md section 2.4 "Time is the leader's stamp, checked").
//!
//! The group does not ask a clock when it applies an entry. It uses the time that the leader wrote into the entry, so every server
//! computes the same. Sessions end by it, holds end by it, deleted files are purged by it. A leader with a wrong clock would therefore
//! delete files too early. This crate is what stands against that:
//!
//! 1. [`sources`]: the server compares its clock with signed answers of at least three independent operators. A clock that is more than
//!    ten seconds off is used for no decision. When no answer comes, the entries go on, and whatever has to wait for a time waits.
//! 2. [`stamp`]: the time that the leader writes. It never goes back, it does not run faster than time passes, and it is not later than
//!    what a majority of the voters shows.
//! 3. [`voters`]: a hold has ended once a majority of the voters says so, each by its own clock.
//! 4. [`mass`]: before many things are deleted at once, all of it is asked again. If something does not fit, the deletion waits and an
//!    operator is told.
//!
//! [`roughtime`] makes and checks the signed questions and answers. [`faults`] is a small model of servers whose clocks jump, for
//! simulations.
//!
//! Example: the clock of the leader jumps one day ahead. The next stamp stays at the time of the last one, because the clock no longer
//! fits the signed answers. A minute later the leader hands over to a server with a good clock. No file is purged a day early.
//!
//! A voter looks at the time of an entry **before** it writes the entry into its log, and sends it back when it lies further ahead of its own
//! clock than the group allows. It never looks at its clock while it applies an entry: two voters whose clocks differ by a second would
//! come to two different states.
//!
//! The crate reads no clock, no file and no network: the server passes in what its clocks show and what the answers said.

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

pub mod clock;
pub mod faults;
pub mod mass;
pub mod roughtime;
pub mod rules;
pub mod sources;
pub mod stamp;
pub mod voters;

pub use clock::{Offset, SteadyTime, WallTime};
pub use mass::{mass_deletion_gate, LastCheck, MassKind, MassPermit, MassWait};
pub use rules::RuleFault;
pub use sources::{
    assess_sources, ClockHealth, OperatorId, SourceCheck, SourceReading, SourceRules,
};
pub use stamp::{Held, How, Leadership, Stamp, StampRules, Stamper, Sure};
pub use voters::{time_has_passed, Passed, VoterClocks, VoterRules, VoterSays, Whose};

#[cfg(test)]
mod hygiene_test;
#[cfg(test)]
mod story_test;
#[cfg(test)]
mod testing;
