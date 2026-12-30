//! Who belongs to the metadata group: every server of the map. Some of them vote, and the others follow: they are sent
//! the log and apply it, and no decision waits for them.
//!
//! One example: a cluster of four servers has three voters. The fourth has shards on its disks and looks after some of
//! the groups, so it has to know which chunks belong to a saved file. It can only know that from a copy of its own that
//! moves with the others.
//!
//! This file only judges and has no network. [`RaftNode`](super::RaftNode) asks the servers and changes the group.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::time::Duration;

use azlin_proto::raft::PROTOCOL_BASE;
use openraft::{BasicNode, ServerState};
use tokio::time::Instant;

use super::Metrics;
use crate::s3d::repair::within_slack;

/// The servers of the metadata group as the map has them, or the block's rows while there is no map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    voters: BTreeSet<u64>,
    servers: BTreeMap<u64, BasicNode>,
}

impl Group {
    /// None when nobody votes, or when one that votes is not among the servers.
    pub fn new(voters: BTreeSet<u64>, servers: BTreeMap<u64, BasicNode>) -> Option<Group> {
        let listed = voters.iter().all(|id| servers.contains_key(id));
        (!voters.is_empty() && listed).then_some(Group { voters, servers })
    }

    /// A group in which everybody votes. None without a server.
    pub fn all_vote(servers: BTreeMap<u64, BasicNode>) -> Option<Group> {
        Group::new(servers.keys().copied().collect(), servers)
    }

    pub fn voters(&self) -> &BTreeSet<u64> {
        &self.voters
    }

    pub fn servers(&self) -> &BTreeMap<u64, BasicNode> {
        &self.servers
    }

    /// The voters with their addresses. They alone form a new group.
    pub fn voting(&self) -> BTreeMap<u64, BasicNode> {
        self.servers
            .iter()
            .filter(|(id, _)| self.voters.contains(id))
            .map(|(id, node)| (*id, node.clone()))
            .collect()
    }
}

impl fmt::Display for Group {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let servers: Vec<u64> = self.servers.keys().copied().collect();
        let voters: Vec<u64> = self.voters.iter().copied().collect();
        write!(f, "{servers:?} with the voters {voters:?}")
    }
}

/// The protocol that a server has to speak before it is sent the log: `own` is that of this leader's release, `voters`
/// what the other voters say now. What they said a week ago does not do: a voter that got a newer release since would let
/// in a server that cannot read the log.
///
/// An entry of a newer protocol is logged only when every member reads it. So the log holds none above the lowest one
/// that a voter speaks. A voter whose new release is still on trial says the base protocol for that time, though the log
/// may hold newer entries, so its word does not count here; nor does one that said nothing.
pub(super) fn needed(own: u32, voters: impl IntoIterator<Item = Option<u32>>) -> u32 {
    voters
        .into_iter()
        .flatten()
        .filter(|said| *said > PROTOCOL_BASE)
        .fold(own, u32::min)
}

/// What a server is that does not vote now, for a leader that wants it in the group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Follower {
    /// It is in the group, or it may come in.
    In,
    /// Nobody knows what it reads. In the group it would hold back every entry of a newer protocol, so it stays outside
    /// until it answers.
    Silent,
    /// Its release cannot read what the log may hold.
    TooOld,
}

impl Follower {
    /// One that is not in the group. It has to answer now: what it `said` earlier may be another release's word.
    pub(super) fn new(said: Option<u32>, needed: u32) -> Follower {
        match said {
            None => Follower::Silent,
            Some(said) if said < needed => Follower::TooOld,
            Some(_) => Follower::In,
        }
    }

    /// One that is in the group already, by its last `word`. It may be down for a week: its word stands, and
    /// nothing waits for it. When it reads less for a time, no newer entry is logged, as with a voter.
    pub(super) fn stays(word: Option<u32>) -> Follower {
        match word {
            None => Follower::Silent,
            Some(_) => Follower::In,
        }
    }
}

/// How far this server's own copy of the metadata is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OwnCopy {
    UpToDate,
    Behind,
    /// No leader has said anything for a while, or this server leads and no majority answers it. It was taken out of the
    /// group, or is cut off, and cannot say what was saved since.
    #[default]
    NotKnown,
}

/// A server that has applied everything that counted so long ago is up to date. A number of entries would not say it: while
/// people write a lot, more than one parcel of entries is always on its way to a healthy server. It is also the longest
/// pause between two words of a leader after which the ones before it still say something.
const STEADY: Duration = Duration::from_secs(3);
/// So far apart are the words that are kept.
const APART: Duration = Duration::from_millis(100);

/// One word of a leader.
#[derive(Debug, Clone, Copy)]
struct Mark {
    /// Up to this entry everything counts.
    committed: u64,
    at: Instant,
}

/// What the leaders said to this server in the last seconds.
#[derive(Debug, Default)]
pub(super) struct Heard {
    newest: Option<Mark>,
    /// The words of the last [`STEADY`] and the one before them, the oldest first.
    earlier: VecDeque<Mark>,
}

impl Heard {
    /// A leader says `at` this time that everything up to `committed` counts.
    pub(super) fn word(&mut self, committed: u64, at: Instant) {
        let since = |mark: &Mark| at.saturating_duration_since(mark.at);
        if self
            .newest
            .as_ref()
            .is_some_and(|last| since(last) > STEADY)
        {
            // a server that was away for an hour is not measured by what counted before
            self.earlier.clear();
        }
        // a new leader may not know yet how far the one before it was
        let committed = self
            .newest
            .map_or(committed, |last| last.committed.max(committed));
        let mark = Mark { committed, at };
        self.newest = Some(mark);
        if self.earlier.back().is_none_or(|last| since(last) >= APART) {
            self.earlier.push_back(mark);
        }
        while self
            .earlier
            .get(1)
            .is_some_and(|next| since(next) >= STEADY)
        {
            self.earlier.pop_front();
        }
    }

    /// How far a server is that has `applied` so much, at `now`. The last word is good for `for_long`.
    fn copy(&self, applied: u64, now: Instant, for_long: Duration) -> OwnCopy {
        let since = |mark: &Mark| now.saturating_duration_since(mark.at);
        let Some(newest) = self.newest.filter(|last| since(last) <= for_long) else {
            return OwnCopy::NotKnown;
        };
        let steady = self.earlier.iter().rev().find(|mark| since(mark) >= STEADY);
        if within_slack(newest.committed, applied)
            || steady.is_some_and(|mark| applied >= mark.committed)
        {
            OwnCopy::UpToDate
        } else {
            OwnCopy::Behind
        }
    }
}

/// How far the copy is of the server whose metrics are `m`, at `now`. A word of the others is good for `for_long`.
///
/// Its own log alone does not say it. A server that was taken out of the group is at the end of its log for ever, and
/// so is one that has just been sent the first piece of a long one.
pub(super) fn own_copy(m: &Metrics, heard: &Heard, now: Instant, for_long: Duration) -> OwnCopy {
    if m.running_state.is_err() {
        // a core that a full disk stopped says for ever what it said last
        return OwnCopy::NotKnown;
    }
    match m.state {
        ServerState::Leader => leading(m, for_long),
        ServerState::Learner
        | ServerState::Follower
        | ServerState::Candidate
        | ServerState::Shutdown => {
            heard.copy(m.last_applied.map_or(0, |at| at.index), now, for_long)
        }
    }
}

/// The same for a server that leads. It applies an entry before it says "saved", so it has all of its own; and once it has
/// applied the first one of its term, it has all that was saved before. The entries that still wait for a majority were
/// promised to nobody.
///
/// It leads only as long as a majority answers it: one that is cut off goes on calling itself the leader, and the others
/// may have chosen another one.
fn leading(m: &Metrics, for_long: Duration) -> OwnCopy {
    let answered = m.millis_since_quorum_ack.map(Duration::from_millis);
    if answered.is_none_or(|ago| ago > for_long) {
        return OwnCopy::NotKnown;
    }
    match m.last_applied {
        Some(at) if at.leader_id.term == m.current_term => OwnCopy::UpToDate,
        Some(_) | None => OwnCopy::Behind,
    }
}

#[cfg(test)]
#[path = "group_test.rs"]
mod tests;
