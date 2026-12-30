//! Whether a message of the leader brings an entry whose time has not come.
//!
//! A server does not take such an entry ([`RaftNode::append`](super::RaftNode::append)): every wait that ends until then would be over. But
//! the time can be in the log already. Then the message brings no news, and a server that refused it would stop the group until that time.
//!
//! Example: for a night no time server could be reached, and the clocks of two of three servers were a day ahead. Entry 950 is of tomorrow
//! and stands in the log of all three, but they know only that 900 counts. All three start again, now with the right time. The new leader
//! sends 950 and its own first entry. Each of them has said "written" for 950 long ago, so it takes both.
//!
//! What it looks at, in this order: the entries of the message that count, the time of the last entry that was applied, and its own log.

use azlin_proto::units::Millis;
use azlin_regbase::LeaderTime;
use openraft::raft::AppendEntriesRequest;
use openraft::{Entry, EntryPayload, LogId};

use super::clock::Ahead;
use super::TypeConfig;

/// The time of an entry that has none, for example one that changes the voters.
const NONE: LeaderTime = LeaderTime::from_secs(0);

/// So many entries of the own log before the message are looked at. The times in a log only grow, so the last one that has a time is
/// enough.
const BACK: u64 = 64;

/// An entry by its number, and its time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Timed {
    /// The number, with the leader that gave it. Two entries with the same one are the same entry.
    pub(super) id: LogId<u64>,
    /// The time in it. 1970: it has none.
    pub(super) time: LeaderTime,
}

impl Timed {
    /// The time in `entry`.
    pub(super) fn of(entry: &Entry<TypeConfig>) -> Timed {
        let time = match &entry.payload {
            EntryPayload::Normal(request) => {
                request.time().and_then(|time| u64::try_from(time).ok())
            }
            EntryPayload::Blank | EntryPayload::Membership(_) => None,
        };
        Timed {
            id: entry.log_id,
            time: time.map_or(NONE, LeaderTime::from_secs),
        }
    }
}

/// What a message of the leader brings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Sent {
    /// The entry before the first one.
    after: Option<LogId<u64>>,
    /// In the order of the log.
    entries: Vec<Timed>,
    /// Up to this entry everything counts.
    counts: Option<LogId<u64>>,
}

/// Where a message meets the log of this server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Meets {
    /// The entry before the message is not in the log. openraft then writes no entry of the message and answers from where on it needs
    /// them.
    Nowhere,
    /// Both logs are the same up to somewhere in the message, and this is the latest time until there.
    UpTo(LeaderTime),
}

impl Sent {
    /// The entries of `req`.
    pub(super) fn of(req: &AppendEntriesRequest<TypeConfig>) -> Sent {
        Sent {
            after: req.prev_log_id,
            entries: req.entries.iter().map(Timed::of).collect(),
            counts: req.leader_commit,
        }
    }

    fn does_count(&self, id: LogId<u64>) -> bool {
        self.counts.is_some_and(|last| id.index <= last.index)
    }

    /// The entry that lies furthest in the future, and by how much. The entries that count are not asked: most voters have them.
    pub(super) fn furthest(
        &self,
        is_ahead: impl Fn(LeaderTime) -> Ahead,
    ) -> Option<(Timed, Millis)> {
        let new = self.entries.iter().filter(|one| !self.does_count(one.id));
        let latest = new.max_by_key(|one| one.time)?;
        match is_ahead(latest.time) {
            Ahead::No => None,
            Ahead::By(by) => Some((*latest, by)),
        }
    }

    /// The latest time in the entries that count.
    pub(super) fn counted(&self) -> LeaderTime {
        let counted = self.entries.iter().filter(|one| self.does_count(one.id));
        counted.map(|one| one.time).max().unwrap_or(NONE)
    }

    /// The numbers of the own entries that [`Sent::meets`] has to see: those of the message and some before it.
    pub(super) fn numbers(&self) -> std::ops::Range<u64> {
        let first = self.after.map_or(0, |after| after.index.saturating_add(1));
        let last = self.entries.last().map_or(first, |one| one.id.index);
        first.saturating_sub(BACK)..last.saturating_add(1)
    }

    /// Where this message meets the own log. `own` are the entries of it with [`Sent::numbers`], and `committed` is the last one that
    /// counts here.
    pub(super) fn meets(&self, committed: Option<LogId<u64>>, own: &[Timed]) -> Meets {
        // what counts is the same in every log
        let there = |after: LogId<u64>| {
            committed.is_some_and(|last| after.index <= last.index)
                || own.iter().any(|one| one.id == after)
        };
        if !self.after.is_none_or(there) {
            return Meets::Nowhere;
        }
        let in_both = own.iter().filter(|one| {
            self.after.is_some_and(|after| one.id.index <= after.index)
                || self.entries.iter().any(|sent| sent.id == one.id)
        });
        Meets::UpTo(in_both.map(|one| one.time).max().unwrap_or(NONE))
    }
}

#[cfg(test)]
#[path = "ahead_test.rs"]
mod tests;
