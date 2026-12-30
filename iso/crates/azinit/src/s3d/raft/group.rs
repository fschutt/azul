//! Who belongs to the metadata group: every server of the map. Some of them vote, and the others follow: they are sent
//! the log and apply it, and no decision waits for them.
//!
//! One example: a cluster of four servers has three voters. The fourth has shards on its disks and looks after some of
//! the groups, so it has to know which chunks belong to a saved file. It can only know that from a copy of its own that
//! moves with the others.
//!
//! This file only judges and has no network. [`RaftNode`](super::RaftNode) asks the servers and changes the group.

use std::collections::{BTreeMap, BTreeSet};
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
/// what the other voters last said.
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
    /// No leader has said anything for a while. The server was taken out of the group, or is cut off, and nobody can
    /// say what was saved since.
    #[default]
    NotKnown,
}

/// The last word of a leader to this server.
#[derive(Debug, Clone, Copy)]
pub(super) struct Heard {
    /// Up to this entry everything counts.
    pub(super) committed: u64,
    pub(super) at: Instant,
}

/// How far the copy is of the server whose metrics are `m`, at `now`. A leader's word is good for `for_long`.
///
/// Its own log alone does not say it. A server that was taken out of the group is at the end of its log for ever, and
/// so is one that has just been sent the first piece of a long one.
pub(super) fn own_copy(
    m: &Metrics,
    heard: Option<Heard>,
    now: Instant,
    for_long: Duration,
) -> OwnCopy {
    let of_the_group = match (m.state, heard) {
        (ServerState::Leader, _) => 0,
        (_, Some(heard)) if now.saturating_duration_since(heard.at) <= for_long => heard.committed,
        (_, Some(_) | None) => return OwnCopy::NotKnown,
    };
    let end = m
        .last_log_index
        .map_or(of_the_group, |own| own.max(of_the_group));
    let applied = m.last_applied.map_or(0, |at| at.index);
    // a few entries are always on their way
    if within_slack(end, applied) {
        OwnCopy::UpToDate
    } else {
        OwnCopy::Behind
    }
}

#[cfg(test)]
#[path = "group_test.rs"]
mod tests;
