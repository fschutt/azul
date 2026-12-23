//! The network between the servers of one owner: azproxy, azci and the storage server use this one.
//!
//! - [`answer`]: what came of a command that several servers got, one row for each.

#![forbid(unsafe_code)]

pub mod answer;
