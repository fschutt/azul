//! The tests of lane W1-S34A: this directory is the lane's; the scaffold declared it.
//!
//! One file per group of the acceptance checks of the brief (section 6); every test is named `s34a_NN_<the check>`, so
//! `cargo test s34a_04` finds the check. A seeded generator (`support::SeededRng`, xorshift64) drives every property,
//! and every clock is a `MonoTime` that the test advances by hand.

mod support;

mod big_requests;
mod bounds;
mod determinism;
mod duplicates;
mod fairness;
mod hygiene;
mod internal_entries;
mod limits;
mod ready;
mod replica_reads;
mod signatures;
mod stats_page;
mod streams;
mod table;
