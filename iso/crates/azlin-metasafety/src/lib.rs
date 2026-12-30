//! No entry can stop a metadata group (planning/architecture.md section 2.4 "No entry can stop the group").
//!
//! Every server that applies the log of a group applies the same entries. So an entry that trips a check while it is applied would stop
//! every server, and again at each restart. Four things stand against that, one after the other:
//!
//! 1. [`dryrun`]: the leader tries each request on a scratch transaction before it writes the entry. What fails there is refused and
//!    is not written; the other requests of the batch go on.
//! 2. [`crashloop`]: a server that stopped three times while it applied the same entry stops trying. It names the entry
//!    ([`status`]) and an operator is told.
//! 3. [`skip`]: the operator signs that this one entry is passed over. [`preflight`] looks first whether that is safe: an entry that
//!    one server has applied is never skipped, because that server would then hold something that the others do not.
//! 4. [`guard`]: what a server asks before each entry: apply it, pass it over, or stop. A signed word that does not count any more, for
//!    example because the map key was ended, passes over no entry: the server stands still there and asks for a new one.
//!
//! [`applyloop`] and [`faults`] are the same rules as a small model, for simulations: three servers, an entry that kills them, a skip.
//!
//! Example: a request makes the program divide by zero. The leader's dry run catches it, the client gets `bad_request`, and the log
//! never holds it. If it is in the log all the same, because the leader ran an older release, then each server stops at it three times,
//! says "entry 50 stops this server", and goes on after `azctl meta skip 50` or with a release that can apply it.
//!
//! The crate reads no clock, no file and no network. What has to last (the marker, the skips) goes through traits; the server keeps it
//! on its disk.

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

pub mod applyloop;
pub mod crashloop;
pub mod dryrun;
pub mod entry;
pub mod faults;
pub mod guard;
pub mod preflight;
pub mod skip;
pub mod status;
mod text;

pub use crashloop::{LastApply, Marker, MarkerFault, MarkerStore, Stuck, STOPS_BEFORE_GIVING_UP};
pub use dryrun::{dry_run_batch, DryRun, DryRunError, Scratch, MAX_BATCH};
pub use entry::EntryHash;
pub use guard::{Guard, GuardError, LeftAlone, Retry, Step, Taken};
pub use preflight::{retry_preflight, skip_preflight, Preflight, RetryPreflight, ServerReport};
pub use skip::{SignedSkip, SkipError, SkipPlace, SkipRecord, VerifiedSkip, MAX_SKIPS};

#[cfg(test)]
mod hygiene_test;
#[cfg(test)]
mod registry_test;
#[cfg(test)]
mod story_test;
#[cfg(test)]
mod testing;
