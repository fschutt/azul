//! The tasks of a team, without azul types.
//!
//! A project lies on the drive of a group. Every task is a file of its own there, named by its number, and all the files merge: a task is the
//! set of the changes that were made to it ([`sheet`]), so two people who change different fields keep both, and of two changes of the same
//! field the later one counts while the other stays in the history.
//!
//! The numbers (`WEB-123`) come from a log that only grows: a device writes a line that asks for twenty numbers, and the order of the lines says
//! which twenty ([`numbers`]). So it can hand out ids without a connection, and no other device has the same ones. Where that cannot hold,
//! because a bucket or a whole virtual machine was set back to an older state, a number can exist twice: then one of the two tasks gets a
//! new number, and the old number leads to both ([`book`]).
//!
//! `sim_test.rs` runs many devices through all of that at random and compares them at the end.

#![forbid(unsafe_code)]
#![warn(missing_docs)]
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

pub mod book;
pub mod exchange;
pub mod file;
pub mod ground;
pub mod ids;
pub mod memory;
pub mod mention;
pub mod moving;
pub mod numbers;
pub mod plan;
pub mod project;
pub mod rank;
pub mod sheet;
pub mod sight;
#[cfg(feature = "space")]
pub mod space;
pub mod stamp;
pub mod task;
pub mod team;

#[cfg(test)]
mod fakes_test;
#[cfg(test)]
mod sim_test;
