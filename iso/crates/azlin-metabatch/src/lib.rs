//! owned by lane W1-S34a
//!
//! Metadata group growth: batching into one entry and one transaction, round robin over accounts, reads from replicas, several groups, moves and the union Bloom sweep.
//! (planning/architecture.md 2.4; build unit S34, lanes W1-S34a, S34b).
//!
//! Placeholder written by the W1-SCAF skeleton commit: the lane replaces this file.

#![forbid(unsafe_code)]

pub mod bloom;
pub mod export;
pub mod groups;
pub mod headroom;
pub mod moves;

#[cfg(test)]
mod tests;
