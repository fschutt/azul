//! owned by lane W1-S40b
//!
//! The metadata group's time guard: stamps bounded by the steady clock and the voters' median, the Roughtime check, destructive time steps agreed by a majority.
//! (planning/architecture.md 2.4; build unit S40, lanes W1-S40b, S40c).
//!
//! Placeholder written by the W1-SCAF skeleton commit: the lane replaces this file.

#![forbid(unsafe_code)]

pub mod roughtime;

#[cfg(test)]
mod tests;
