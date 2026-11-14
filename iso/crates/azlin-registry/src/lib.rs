//! owned by lane W1-S9a
//!
//! The registry's tables, apply plumbing and family rules, and the session, devices, account, keys, check and dispatch units of the metadata group.
//! (planning/architecture.md 2.4, 5.3, 5.11; build unit S9, lanes W1-S9a, S9b, S9c, S9d, S9f, S9g, S9i).
//!
//! Placeholder written by the W1-SCAF skeleton commit: the lane replaces this file.

#![forbid(unsafe_code)]

pub mod account;
pub mod check;
pub mod devices;
pub mod dispatch;
pub mod keys;
pub mod session;
