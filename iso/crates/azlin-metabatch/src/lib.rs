//! Metadata group growth: batching into one entry and one transaction, round robin over accounts, reads from replicas,
//! several groups, moves and the union Bloom sweep (planning/architecture.md section 2.4; build unit S34, lanes
//! W1-S34a and W1-S34b).
//!
//! Lane W1-S34a owns this file and the four modules of one group's leader:
//!
//! - [`queue`]: the value types of a request (`MonoTime`, `AccountKey`, `RequestId`, `Cost`, `Request`) and the per-account
//!   FIFO lines served round robin;
//! - [`batcher`]: [`Batcher`], the leader's queue between "requests arrive" and "one Raft entry": up to 2 ms or 1,000
//!   requests, filled round robin over accounts, with the leader's own entries first;
//! - [`stats`]: what the capacity page shows (batches, waits, the peak of requests a second);
//! - [`replica`]: [`replica_decision`], where a read may be answered ("Reads go to any replica where that is safe").
//!
//! The groups, the account move, the export, the union Bloom rule and the headroom (`groups`, `moves`, `export`, `bloom`,
//! `headroom`) are lane W1-S34b's; their files are stubs until it fills them.
//!
//! Pure logic (planning/architecture.md 1.4 rules 1 and 3): no clock, no I/O, no randomness, no hash iteration order.
//! The caller passes the monotonic time in and runs the loop; S34-int is that caller (the leader loop in
//! `azinit/s3d/raft`, the replica read handlers of S6, AzCtl's capacity page).

#![forbid(unsafe_code)]
// planning/architecture.md 1.4 rule 11 and the QUALITY rules: no panic in the leader's loop
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

pub mod batcher;
pub mod bloom;
pub mod export;
pub mod groups;
pub mod headroom;
pub mod moves;
pub mod queue;
pub mod replica;
pub mod stats;

pub use batcher::{
    Batch, BatchLimits, Batcher, FlushReason, Limit, LimitsError, Refused, DEFAULT_MAX_BYTES,
    DEFAULT_MAX_QUEUED_PER_ACCOUNT, DEFAULT_MAX_QUEUED_TOTAL, DEFAULT_MAX_REQUESTS,
    DEFAULT_MAX_WAIT, INTERNAL_COST_MAX, INTERNAL_MAX,
};
pub use queue::{AccountKey, Cost, MonoTime, Request, RequestId};
pub use replica::{
    replica_decision, Found, ReadDecision, ReadKind, ReplicaPolicy, ReplicaState,
    DEFAULT_MAX_ENTRIES_BEHIND, DEFAULT_MAX_SILENCE,
};
pub use stats::{BatchStats, PeakMeter, WaitHistogram, PEAK_SLOTS, PEAK_WINDOW, WAIT_BUCKETS};

#[cfg(test)]
mod tests;
