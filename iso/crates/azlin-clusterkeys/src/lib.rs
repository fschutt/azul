//! owned by lane W1-S42a
//!
//! Cluster versions and keys: version types, finalize and rollback, the groups' identity keys, the cluster root and the recovery kit, the payments key's shares.
//! (planning/architecture.md 2.4, 2.11, 2.19, 2.20; build unit S42, lanes W1-S42a, S42b).
//!
//! Placeholder written by the W1-SCAF skeleton commit: the lane replaces this file.

#![forbid(unsafe_code)]

pub mod identity;
pub mod kit;
pub mod root;
pub mod shares;

#[cfg(test)]
mod tests;
