//! Which entries of the log delete many things because time went by.
//!
//! The leader looks here at every entry before it logs it. Such an entry needs a permit ([`super::TimeKeeper::permit`]); all others go on
//! whatever the clocks say. A new kind of entry does not compile until it stands in [`deletes`].
//!
//! Example: the tick that ends kept versions names the date "deleted before 30 November". It waits while the clock of the leader stands in
//! next year. The delete of one file, which its owner asked for in the same moment, is logged: the file can be restored for thirty days.

use azlin_proto::raft::{OrderFrom, RaftRequest};
use azlin_regbase::LeaderTime;
use azlin_registry::canon::from_slice;
use azlin_registry::dispatch::origin::Job;
use azlin_registry::dispatch::{Command, Sender};
use azlin_timeguard::MassKind;

/// Whether an entry deletes by the clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deletes {
    /// It does not. It is logged whatever the clocks say.
    NotByTime,
    /// It does: what is due by this date.
    ByTime {
        /// What it deletes.
        kind: MassKind,
        /// The latest date in it.
        up_to: LeaderTime,
    },
}

/// Looks at one entry, and at those inside it.
#[must_use]
pub fn deletes(request: &RaftRequest) -> Deletes {
    match request {
        RaftRequest::Retention {
            at,
            uploads_before,
            cold_before,
            purge,
        }
        | RaftRequest::RetentionPage {
            at,
            uploads_before,
            cold_before,
            purge,
            limit: _,
        } => {
            let windows = purge.iter().map(|(_, before)| *before);
            by_time(
                MassKind::Purge,
                windows.chain([*at, *uploads_before, *cold_before]),
            )
        }
        RaftRequest::BucketPurge { at, .. } | RaftRequest::PurgeBucketPage { at, .. } => {
            by_time(MassKind::Purge, [*at])
        }
        RaftRequest::GcDone { before } => by_time(MassKind::LongDeleteQueue, [*before]),
        RaftRequest::Registry {
            from: _,
            at,
            order,
            objects,
        } => match (of_the_registry(order), objects) {
            (Regular::Work, _) => by_time(MassKind::Purge, [*at]),
            (Regular::Other, Some(objects)) => deletes(objects),
            (Regular::Other, None) => Deletes::NotByTime,
        },
        RaftRequest::Charged { inner, .. }
        | RaftRequest::PutIfMoved { inner }
        | RaftRequest::PutIfAbsent { inner }
        | RaftRequest::Asked { inner, .. }
        | RaftRequest::Proposed { inner, .. } => deletes(inner),
        RaftRequest::Batch { requests } => requests
            .iter()
            .map(deletes)
            .find(|one| *one != Deletes::NotByTime)
            .unwrap_or(Deletes::NotByTime),
        RaftRequest::Put { .. }
        | RaftRequest::Delete { .. }
        | RaftRequest::DeleteMoved { .. }
        | RaftRequest::MultipartCreate { .. }
        | RaftRequest::PartPut { .. }
        | RaftRequest::MultipartComplete { .. }
        | RaftRequest::MultipartAbort { .. }
        | RaftRequest::PieceRelocated { .. }
        | RaftRequest::PieceMissing { .. }
        | RaftRequest::Restore { .. }
        | RaftRequest::RestorePage { .. }
        | RaftRequest::ColdMoved { .. }
        | RaftRequest::Noop
        | RaftRequest::SessionOpen { .. }
        | RaftRequest::SessionAbort { .. }
        | RaftRequest::Commit { .. }
        | RaftRequest::PartCommit { .. }
        | RaftRequest::Liveness { .. }
        | RaftRequest::FoundGroup { .. }
        | RaftRequest::DrainAdvice { .. } => Deletes::NotByTime,
    }
}

fn by_time(kind: MassKind, dates: impl IntoIterator<Item = i64>) -> Deletes {
    let latest = dates.into_iter().max().unwrap_or(0);
    Deletes::ByTime {
        kind,
        up_to: LeaderTime::from_secs(u64::try_from(latest).unwrap_or(0)),
    }
}

/// Whether an order of the registry is its regular work.
enum Regular {
    /// It is: new devices that nobody confirmed end, and the data of accounts that were closed long enough ago.
    Work,
    /// Another order.
    Other,
}

fn of_the_registry(order: &[u8]) -> Regular {
    // bytes that do not read are no order: the group refuses them right after
    let Ok(order) = from_slice::<Command>(order) else {
        return Regular::Other;
    };
    match order.kind().sender() {
        Sender::Cluster(Job::Tick) => Regular::Work,
        Sender::Cluster(Job::Keys | Job::LinkCounts | Job::Map)
        | Sender::People
        | Sender::Service(_) => Regular::Other,
    }
}

#[cfg(test)]
#[path = "gate_test.rs"]
mod tests;
