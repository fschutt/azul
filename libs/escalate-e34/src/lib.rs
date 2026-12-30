//! Two doors that open for a signed paper from outside the account: the word of a company's sign-in ("this is
//! Anna"), and the word of the operator that the storage was set back to a copy (planning/architecture.md
//! section 12 E3 and E4, sections 2.17, 5.13, 7.3 and 7.6; build unit S47).
//!
//! *Example.* The servers burnt down on Friday, and the newest copy is of Thursday. Every device has seen Friday
//! and refuses Thursday, and it is right to do so: a server that shows an old state usually hides something. One
//! signature makes the difference, the one of the map key, which lies on the operator's computer and on no server.
//!
//! | module | what is in it |
//! |---|---|
//! | [`operator`] | an operator with a root key and map keys, all real ones, and the restores that they sign |
//! | [`provider`] | a company's sign-in with real keys, and every token that somebody could forge |
//!
//! The tests: `restores.rs` asks who may set a device back, `cluster_comes_back.rs` plays the fire and the thief who
//! has the old map key, `tokens.rs` holds each forged token against the check.
//!
//! It is a library for tests and nobody ships it. It reads no clock and no file, and all its random bytes come from a
//! number, so each run is the same.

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

pub mod operator;
pub mod provider;

pub use azlin_escalate_e2::{check, Fault};
