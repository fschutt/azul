//! How far the times in the log of this server go.
//!
//! A server takes no entry of the future, unless its log is that far already ([`RaftNode::append`](super::RaftNode::append)). To see that, it
//! is not enough to look at the entries that were applied: an entry can stand in the log and not count yet.
//!
//! Example: this server does not know the time and takes entry 7, which is of tomorrow. A moment later it knows the time. The next message
//! brings entry 8 of the same second, and the word that 7 counts. Without [`Taken`] it would refuse both, and it would never hear that 7
//! counts.

use azlin_regbase::LeaderTime;
use openraft::raft::{AppendEntriesRequest, AppendEntriesResponse};
use openraft::{EntryPayload, LogId};

use super::TypeConfig;

/// The time of an entry that has none, for example one that changes the voters.
const NONE: LeaderTime = LeaderTime::from_secs(0);

/// What a message of the leader brings: the entries with their times.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Sent {
    /// The entry before them.
    after: Option<LogId<u64>>,
    /// In the order of the log.
    entries: Vec<(LogId<u64>, LeaderTime)>,
}

impl Sent {
    /// The entries of `req`.
    pub(super) fn of(req: &AppendEntriesRequest<TypeConfig>) -> Sent {
        let time = |payload: &EntryPayload<TypeConfig>| match payload {
            EntryPayload::Normal(request) => request
                .time()
                .and_then(|time| u64::try_from(time).ok())
                .map_or(NONE, LeaderTime::from_secs),
            EntryPayload::Blank | EntryPayload::Membership(_) => NONE,
        };
        let entries = req.entries.iter();
        Sent {
            after: req.prev_log_id,
            entries: entries.map(|e| (e.log_id, time(&e.payload))).collect(),
        }
    }

    /// Each entry with its time.
    pub(super) fn entries(&self) -> &[(LogId<u64>, LeaderTime)] {
        &self.entries
    }
}

/// The end of the log, as this server has written it since it started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Taken {
    /// It has written none yet.
    #[default]
    NoneYet,
    /// Up to this entry.
    UpTo {
        /// The last one.
        entry: LogId<u64>,
        /// The latest time in it and in those before it, as far as they were seen.
        time: LeaderTime,
    },
}

impl Taken {
    /// The latest time in the log where `sent` goes on. 1970 when `sent` does not go on from the entry that was written last: another
    /// leader may have replaced it, and then its time says nothing about the log of now.
    pub(super) fn before(self, sent: &Sent) -> LeaderTime {
        match self {
            Taken::UpTo { entry, time }
                if sent.after == Some(entry) || sent.entries.iter().any(|(id, _)| *id == entry) =>
            {
                time
            }
            Taken::UpTo { .. } | Taken::NoneYet => NONE,
        }
    }

    /// After openraft has answered to `sent`.
    #[must_use]
    pub(super) fn after(self, sent: &Sent, answer: &AppendEntriesResponse<u64>) -> Taken {
        let up_to = match answer {
            AppendEntriesResponse::Success => u64::MAX,
            AppendEntriesResponse::PartialSuccess(Some(up_to)) => up_to.index,
            AppendEntriesResponse::PartialSuccess(None)
            | AppendEntriesResponse::Conflict
            | AppendEntriesResponse::HigherVote(_) => return self,
        };
        let (mut taken, mut time) = (self, self.before(sent));
        for (entry, at) in sent.entries.iter().filter(|(id, _)| id.index <= up_to) {
            time = time.max(*at);
            taken = Taken::UpTo {
                entry: *entry,
                time,
            };
        }
        taken
    }
}

#[cfg(test)]
#[path = "taken_test.rs"]
mod tests;
