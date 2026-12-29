//! Reads on replicas (planning/architecture.md section 2.4, "Reads go to any replica where that is safe"; 2.5 `lagging`;
//! 12 E7 "revocation on replicas").
//!
//! One pure function, [`replica_decision`], says what a node does with a request it is asked to answer: serve it from
//! the state it has, serve it marked possibly stale, tell the client `lagging`, say the row is not found, forward it
//! to the leader, or send the client away for a while. The plan's rules, in the order the function applies them:
//!
//! - **Rows that never change.** "Object rows and their stripe lists never change after their commit (a new version
//!   is a new row), so any voter or learner that has applied the commit answers `object_get` and `object_locate`." A row the
//!   replica has is served, however far behind the replica is. `head_get` "may come from any replica too: a device
//!   refuses a head older than one it has seen (5.13), so a stale answer costs a retry, never a rollback". The same
//!   holds for the two other append-only reads, `head_list` and `log_get` (drift X-DELTA-W1S34A-3).
//! - **A row the replica does not have.** "A replica that has not applied it yet answers `lagging`, and the client
//!   asks the leader." But a replica that has not applied a commit cannot tell "the row does not exist" from "I have
//!   not applied it" (drift D-16): it proves absence from the `min_index` the client sends (the log index of the
//!   commit answer it reads after) or, without one, from the heartbeat (heard the leader recently, at most a few
//!   entries behind). No proof: `lagging`.
//! - **Only the leader answers what must be exact.** "Only writes go to the leader: sessions, commits, `head_set`,
//!   refresh, appends, team-log entries." So does `object_verify` (durability evidence that a stale replica may not give).
//! - **Revocation.** "A revoked device gets no answer once the lag bound has passed" (12 E7): the access check of a
//!   replica that is not provably current is forwarded to the leader instead of answered.
//! - **Without a majority, read-only.** "A side of a network split that holds no majority cannot write [...] Its nodes
//!   keep serving reads from the state they have and answer writes with `retry_after`. A read that would need the
//!   leader comes from the newest replica, marked possibly stale." There is no leader to ask, so never `lagging`.
//!
//! "The leader holds no device connections: `watch` streams end on every node (5.13)": the function has no parameter
//! for a device or a stream, and the signature is pinned by a test.
//!
//! Caller: S6's verb handlers (`object_get`, `object_locate`, `head_get`, `head_list`, `log_get`, `object_verify` on a replica),
//! the node's access check before any answer (S34-int), and the write path's redirect to the leader.

use azlin_proto::units::Millis;

use crate::queue::MonoTime;

/// How long a replica may have gone without hearing its leader and still count as current **est.** (planning/
/// architecture.md 12 E7 "the lag bound" names no number; drift X-DELTA-W1S34A-2: DRIFT-PROPOSALS X-D-18 recommends 30
/// s, to be a `node_config` limit of the table in 2.5 at INT-WIRE).
pub const DEFAULT_MAX_SILENCE: Millis = Millis::new(30_000);

/// How many log entries a replica may be behind the leader's commit index it last heard and still count as current
/// **est.** (X-D-18 recommends 1,000, with the 30 s above).
pub const DEFAULT_MAX_ENTRIES_BEHIND: u32 = 1_000;

/// What a request asks of the node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReadKind {
    /// `object_get`: an object row and its stripe list.
    ObjectGet,
    /// `object_locate`: where the stripes of an object are.
    ObjectLocate,
    /// `head_get`: a space's head.
    HeadGet,
    /// `head_list`: a space's head history.
    HeadList,
    /// `log_get`: an append log's records.
    LogGet,
    /// `object_verify`: durability evidence, which only the leader may give.
    ObjectVerify,
    /// An access check on revocation-sensitive state: is this device still valid, is the account locked. A replica
    /// that answers requests makes one for each, before the read itself.
    RegistryCheck,
    /// Everything else: sessions, commits, `head_set`, refresh, appends, team-log entries, and every read the plan does
    /// not release to replicas. Only the leader answers (drift X-DELTA-W1S34A-3).
    Write,
}

/// What a node knows about itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplicaState {
    /// The log index this node has applied.
    pub applied: u64,
    /// The commit index of the leader's last heartbeat this node heard; none before the first.
    pub leader_commit_seen: Option<u64>,
    /// When this node last heard its leader; none before the first.
    pub last_heard_leader: Option<MonoTime>,
    /// This node is the group's leader (and ready: it has applied what it committed).
    pub is_leader: bool,
    /// This node is on the side of a split that holds a majority of the voters.
    pub has_majority: bool,
}

/// How current a replica must be to say what it says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplicaPolicy {
    /// The longest a replica may have gone without hearing its leader.
    pub max_silence: Millis,
    /// The most entries a replica may be behind the commit index it last heard.
    pub max_entries_behind: u32,
}

impl Default for ReplicaPolicy {
    fn default() -> ReplicaPolicy {
        ReplicaPolicy {
            max_silence: DEFAULT_MAX_SILENCE,
            max_entries_behind: DEFAULT_MAX_ENTRIES_BEHIND,
        }
    }
}

/// Whether the node has the row the request asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    Row,
    Absent,
}

/// What the node does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadDecision {
    /// Answer from the state this node has.
    Serve,
    /// Answer from the state this node has and mark the answer possibly stale (no majority: nobody to ask).
    ServePossiblyStale,
    /// Answer `lagging` (planning/architecture.md 2.5: class elsewhere): this replica has not applied the row yet and
    /// the client asks the leader.
    Lagging,
    /// Answer `not_found`: the row does not exist, which this node can prove.
    NotFound,
    /// Forward the request to the leader instead of answering it.
    Leader,
    /// Answer `retry_after` (2.5: class after): no majority to write with or to check against, or a leader that has not
    /// caught up with the client's own commit.
    RetryAfter,
}

/// How the `min_index` a client sends compares with what this node applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hint {
    /// The node has not applied the commit the client read after.
    Behind,
    /// The node has applied it.
    Reached,
    /// The client sent none.
    Missing,
}

fn hint_of(min_index: Option<u64>, applied: u64) -> Hint {
    let Some(index) = min_index else {
        return Hint::Missing;
    };
    if applied < index {
        Hint::Behind
    } else {
        Hint::Reached
    }
}

/// Whether the node is provably current: on the side that holds a majority, and either the leader (it has applied what
/// it committed) or a replica that heard its leader within `max_silence` and is at most `max_entries_behind` entries
/// behind the commit index it heard. A replica that never heard its leader, or never learned a commit index, is not.
// DRIFT X-DELTA-W1S34A-4: the brief lists `leader_commit_seen <= applied` and `at most max_entries_behind` as two
// conditions; read as one bound (entries behind at most max_entries_behind), and a majority is needed to be current.
fn current(r: &ReplicaState, p: &ReplicaPolicy, now: MonoTime) -> bool {
    if !r.has_majority {
        return false;
    }
    if r.is_leader {
        return true;
    }
    let (Some(heard), Some(commit)) = (r.last_heard_leader, r.leader_commit_seen) else {
        return false;
    };
    now.since(heard) <= p.max_silence
        && commit.saturating_sub(r.applied) <= u64::from(p.max_entries_behind)
}

/// A write: the leader answers it, on the side that holds a majority; anywhere else it is `retry_after` or a redirect.
fn write(r: &ReplicaState) -> ReadDecision {
    if !r.has_majority {
        ReadDecision::RetryAfter
    } else if r.is_leader {
        ReadDecision::Serve
    } else {
        ReadDecision::Leader
    }
}

/// The access check: never without a majority; on the leader; on a replica only when it is provably current and not
/// behind the client's own commit.
fn access_check(
    min_index: Option<u64>,
    r: &ReplicaState,
    p: &ReplicaPolicy,
    now: MonoTime,
) -> ReadDecision {
    if !r.has_majority {
        ReadDecision::RetryAfter
    } else if r.is_leader || (hint_of(min_index, r.applied) != Hint::Behind && current(r, p, now)) {
        ReadDecision::Serve
    } else {
        ReadDecision::Leader
    }
}

/// A row this node does not have. Absence is proved by the client's index (the node applied the commit the client read
/// after) or, without an index, by being current. Without proof: no majority means nobody to ask, so the answer is
/// served marked possibly stale; the leader that has not caught up with the client's commit says `retry_after`; a
/// replica says `lagging` and the client asks the leader.
fn absent(hint: Hint, r: &ReplicaState, p: &ReplicaPolicy, now: MonoTime) -> ReadDecision {
    let proved = match hint {
        Hint::Behind => false,
        Hint::Reached => true,
        Hint::Missing => current(r, p, now),
    };
    if proved {
        ReadDecision::NotFound
    } else if !r.has_majority {
        ReadDecision::ServePossiblyStale
    } else if r.is_leader {
        // DRIFT X-DELTA-W1S34A-5: the plan does not say what a leader answers that is behind the client's index
        ReadDecision::RetryAfter
    } else {
        ReadDecision::Lagging
    }
}

/// A read any replica may answer: a row the node has is served, a row it lacks is [`absent`].
fn replica_read(
    found: Found,
    min_index: Option<u64>,
    r: &ReplicaState,
    p: &ReplicaPolicy,
    now: MonoTime,
) -> ReadDecision {
    match found {
        Found::Row => ReadDecision::Serve,
        Found::Absent => absent(hint_of(min_index, r.applied), r, p, now),
    }
}

/// A read only the leader answers exactly: a replica forwards it, or serves it marked possibly stale when there is no
/// majority (so no leader to forward to).
fn leader_read(
    found: Found,
    min_index: Option<u64>,
    r: &ReplicaState,
    p: &ReplicaPolicy,
    now: MonoTime,
) -> ReadDecision {
    if !r.has_majority {
        ReadDecision::ServePossiblyStale
    } else if !r.is_leader {
        ReadDecision::Leader
    } else {
        match found {
            Found::Row => ReadDecision::Serve,
            Found::Absent => absent(hint_of(min_index, r.applied), r, p, now),
        }
    }
}

/// What this node does with a request of `kind`, for which it has (`found`) the row or not.
///
/// `min_index` is the log index of the commit answer the client is reading after (a request header key of the
/// contract, planning/architecture.md 2.5 `lagging`; drift D-16): the client's lower bound, which the node compares
/// with its own applied index. `r` is what the node knows about itself and `p` how current a replica must be; `now` is
/// the node's monotonic clock. `found` is not read for [`ReadKind::Write`] and [`ReadKind::RegistryCheck`]: an access
/// check evaluates the rows it reads (an absent row is the check's own refusal), and this function only says whether
/// this node may evaluate it.
///
/// There is no wildcard arm: a new [`ReadKind`] does not compile until it has its rule here.
#[must_use]
// DRIFT X-DELTA-W1S34A-9: `found` is not read for Write and RegistryCheck.
pub fn replica_decision(
    kind: ReadKind,
    found: Found,
    min_index: Option<u64>,
    r: &ReplicaState,
    p: &ReplicaPolicy,
    now: MonoTime,
) -> ReadDecision {
    match kind {
        ReadKind::Write => write(r),
        ReadKind::RegistryCheck => access_check(min_index, r, p, now),
        ReadKind::ObjectVerify => leader_read(found, min_index, r, p, now),
        ReadKind::ObjectGet
        | ReadKind::ObjectLocate
        | ReadKind::HeadGet
        | ReadKind::HeadList
        | ReadKind::LogGet => replica_read(found, min_index, r, p, now),
    }
}
