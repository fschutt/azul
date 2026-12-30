//! The Raft setup, on top of openraft. Each block of nodes is one Raft group. Its log carries
//! `RaftRequest`s, and its state machine is `meta.db`. Followers forward writes and linearizable
//! reads to the leader (see the `cluster` module).
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

mod batch;
pub mod clock;
pub mod group;
pub mod network;
pub mod stops;
pub mod stops_door;
mod taken;
mod trial;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use azlin_metabatch::BatchStats;
use azlin_proto::raft::{RaftRequest, RaftResponse, BATCH_PROTOCOL};
use azlin_regbase::LeaderTime;
use azlin_timeguard::{Leadership, MassKind, MassPermit, Stamp, Sure};
use futures::future::BoxFuture;
use openraft::error::{CheckIsLeaderError, ClientWriteError, RaftError};
use openraft::metrics::WaitError;
use openraft::raft::{AppendEntriesRequest, AppendEntriesResponse};
use openraft::{BasicNode, ChangeMembers, Config, Raft, RaftMetrics};
use serde::{Deserialize, Serialize};

use self::clock::gate::{deletes, Deletes};
use self::clock::stamps::{Leads, NoStamp, NotSigned};
use self::clock::{Ahead, TimeKeeper};
pub use self::group::{Group, OwnCopy};
use self::taken::{Sent, Taken};
use super::meta::{LogStore, StateMachine};

openraft::declare_raft_types!(
    pub TypeConfig:
        D = RaftRequest,
        R = RaftResponse,
        NodeId = u64,
        Node = BasicNode,
        SnapshotData = tokio::fs::File,
);

pub type Metrics = RaftMetrics<u64, BasicNode>;

/// Why a proposal did not answer (ARCH27 K6): the two ways it can fail for now are apart, because
/// one of them may still apply.
#[derive(Debug, Clone, thiserror::Error)]
pub enum ProposeError {
    /// Not the leader: forward there (`None` while an election is running). Nothing was logged.
    #[error("not the leader (leader: {0:?})")]
    NotLeader(Option<u64>),
    /// Refused before the log (the delete throttle, a full metadata disk, the protocol gate, a
    /// check of the leader's): nothing of it applies, and trying again is safe.
    #[error("not proposed: {0}")]
    NotProposed(String),
    /// Handed to the log with no answer in time, or the core stopped meanwhile: it may still
    /// apply. It is answered "unavailable", but nothing that undoes the steps before it may run as
    /// for a refusal, and it is never proposed again as if it had not been (K2-1, K2-3, K2-4).
    #[error("may still apply: {0}")]
    MaybeApplied(String),
    /// Any other openraft error, before the log. The caller reports it as an internal error.
    #[error("raft: {0}")]
    Fatal(String),
}

impl azlin_proto::outcome::MayHaveApplied for ProposeError {
    fn may_have_applied(&self) -> bool {
        matches!(self, ProposeError::MaybeApplied(_))
    }
}

/// What one `client_write` came to (`None`: no answer within [`PROPOSE_WAIT`]). ARCH27 K6: the
/// two ways a proposal fails for now are apart. A write handed to the log that got no answer, or
/// whose core stopped meanwhile, may still apply ([`ProposeError::MaybeApplied`]); one that was
/// never logged here is [`ProposeError::NotLeader`] or [`ProposeError::Fatal`].
pub(crate) fn write_outcome(
    written: Option<Result<RaftResponse, RaftError<u64, ClientWriteError<u64, BasicNode>>>>,
) -> Result<RaftResponse, ProposeError> {
    let Some(written) = written else {
        return Err(ProposeError::MaybeApplied(format!(
            "the entry did not commit within {} s (no majority answers this leader); it may still apply",
            PROPOSE_WAIT.as_secs()
        )));
    };
    match written {
        Ok(r) => Ok(r),
        Err(RaftError::APIError(ClientWriteError::ForwardToLeader(f))) => {
            Err(ProposeError::NotLeader(f.leader_id))
        }
        Err(RaftError::APIError(e)) => Err(ProposeError::Fatal(e.to_string())),
        // the core stopped on a storage failure and starts again by itself (keep_running): the
        // entry may be in the log already, so it is answered 503 and never proposed again as if
        // it had not been
        Err(RaftError::Fatal(e)) => Err(ProposeError::MaybeApplied(format!(
            "the Raft core stopped ({e}); the entry may still apply"
        ))),
    }
}

/// Why entries of the leader were not written into the log of this server.
#[derive(Debug, thiserror::Error)]
pub enum NotAppended {
    /// openraft's own words.
    #[error(transparent)]
    Raft(#[from] Box<RaftError<u64>>),
    /// The time in an entry lies in the future.
    #[error("entry {index} of server {leader} lies {secs} seconds in the future, so it is not taken: the clock of that server is wrong")]
    Ahead {
        /// The number of the entry.
        index: u64,
        /// The server that sent it.
        leader: u64,
        /// By so much, by the clock of this server.
        secs: u64,
    },
    /// An entry lies in the future by the clock of this server, and it cannot find out whether the log has been there already.
    #[error("the time of the last entry cannot be read: {0}")]
    LogNotRead(String),
}

impl From<RaftError<u64>> for NotAppended {
    fn from(why: RaftError<u64>) -> NotAppended {
        NotAppended::Raft(Box::new(why))
    }
}

/// How long a change of the voters waits until its new servers hold the log. A snapshot of a big meta.db takes longer to copy: then the
/// voters stay for now, the copying goes on, and the next round asks again.
const NEW_VOTER_WAIT: Duration = Duration::from_secs(60);

/// Why the voters of the group stay as they are ([`RaftNode::change_membership`]).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VotersStay {
    #[error("this node's Raft is not running")]
    NoCore,
    #[error("this node does not lead the group any more")]
    NotLeader,
    /// These servers are to be in the group and gave no answer. They stay outside.
    #[error("no answer from server(s) {0:?}, which the map names")]
    NoAnswer(Vec<u64>),
    /// These servers are to be in the group, and their release cannot read what its log may hold. They stay outside.
    #[error("server(s) {0:?} run a release that cannot read the group's log: install the current one there")]
    TooOld(Vec<u64>),
    /// These servers are to vote and do not hold the log yet. They are sent it, without a vote.
    #[error("server(s) {0:?}, which are to vote, do not hold the log yet")]
    Behind(Vec<u64>),
    /// openraft's own words.
    #[error("{0}")]
    Refused(String),
}

impl From<RaftError<u64, ClientWriteError<u64, BasicNode>>> for VotersStay {
    fn from(e: RaftError<u64, ClientWriteError<u64, BasicNode>>) -> VotersStay {
        match e {
            RaftError::APIError(ClientWriteError::ForwardToLeader(_)) => VotersStay::NotLeader,
            RaftError::APIError(e @ ClientWriteError::ChangeMembershipError(_)) => {
                VotersStay::Refused(e.to_string())
            }
            RaftError::Fatal(e) => VotersStay::Refused(e.to_string()),
        }
    }
}

/// Whether each of `new` holds the log up to `index`, as the leader's metrics `m` have it.
fn all_hold(m: &Metrics, new: &[u64], index: u64) -> Result<(), VotersStay> {
    let Some(held) = &m.replication else {
        return Err(VotersStay::NotLeader);
    };
    let behind: Vec<u64> = new
        .iter()
        .copied()
        .filter(|id| !matches!(held.get(id), Some(Some(last)) if last.index >= index))
        .collect();
    if behind.is_empty() {
        Ok(())
    } else {
        Err(VotersStay::Behind(behind))
    }
}

/// This node's Raft instance.
pub struct RaftNode {
    /// The openraft handle ([`RaftNode::handle`]). A core that a storage failure stopped is
    /// started anew in its place ([`keep_running`]); none while a start did not succeed (an entry
    /// that cannot apply yet, a full disk): the node stays up and tries again (REVIEW28 B5-4).
    raft: std::sync::RwLock<Option<Raft<TypeConfig>>>,
    /// Why the last start of a core failed; none while one runs.
    last_start_error: std::sync::Mutex<Option<String>>,
    /// What a new core starts from: the same log and state machine.
    id: u64,
    config: Arc<Config>,
    net: network::Links,
    log: LogStore,
    sm: StateMachine,
    /// Set by [`RaftNode::shutdown`]: a core that stops then stays stopped.
    stopping: AtomicBool,
    /// Whether the full metadata disk was said already (once per spell, as an event).
    full_told: AtomicBool,
    /// The Raft protocol each member of the group last said it speaks ([`Words`]), which the
    /// protocol gate reads ([`RaftNode::gate`]).
    words: Words,
    /// How a member is asked which protocol it speaks: its ping; a test's script.
    asker: std::sync::RwLock<Asker>,
    /// Until when this node grants no vote ([`RaftNode::vote`]): it started without a vote in
    /// its log (a new node, or one that lost both log copies), so it may have voted in a term
    /// already (R37).
    no_votes_until: Option<tokio::time::Instant>,
    /// This node's release came by kexec and is not promoted yet (init's status says so,
    /// [`RaftNode::set_upgrade_pending`]): init reboots into the release before it when this one
    /// fails, so the node does not tell its group it speaks a protocol that release cannot read
    /// ([`RaftNode::protocol`], X-DELTA-NODE2-4).
    upgrade_pending: AtomicBool,
    /// What a leader last said to this server ([`RaftNode::append`]).
    heard: std::sync::Mutex<group::Heard>,
    /// The writes that wait for the next entry. One entry takes up to a thousand of them.
    queue: batch::Queue,
    /// Whoever logs holds it until the entries are applied, so that the next ones are tried on what these left.
    turn: tokio::sync::Mutex<()>,
    /// Whether this server knows what time it is ([`RaftNode::time`]).
    time: Arc<TimeKeeper>,
    /// The last entry that was not taken because its time lies in the future. It stands in the log of this program once.
    refused_entry: AtomicU64,
    /// How far the times in its log go.
    taken: std::sync::Mutex<Taken>,
    /// Whether this server waits for another one to lead ([`Silence`]).
    silent: AtomicBool,
}

/// How long a proposal waits for its entry to commit and apply: a leader cut off from its
/// majority answers 503 after this instead of holding the request for the whole partition
/// (R23).
const PROPOSE_WAIT: Duration = Duration::from_secs(10);

/// How long the leader waits before a trial until its own copy has everything that is in the log. A new leader has to catch
/// up first, and one that is cut off from the others does not get there: then the writes hear that they were not logged.
const COPY_WAIT: Duration = Duration::from_secs(5);

/// How often the leader looks whether its clock is good enough to lead.
const LOOK_EVERY: Duration = Duration::from_secs(10);

/// The same after nobody took over. Each try costs the group some seconds without a write.
const LOOK_AGAIN: Duration = Duration::from_secs(600);

/// How often every member is asked for its Raft protocol, by every node, leader or not: a node
/// that becomes the leader already knows what the members said, a member that comes back from an
/// upgrade is read at its new word within this long ([`protocol_loop`]).
const SPOKE_EVERY: Duration = Duration::from_secs(15);

/// A round of questions is never started closer than this to the one before it, whoever asks
/// for it: a write that finds a member without a word asks the loop for a round at once
/// ([`Words::kick`]) instead of waiting for [`SPOKE_EVERY`], and a member that is down and never
/// answered costs one connect attempt per this long, off the write path.
const MIN_ROUND_GAP: Duration = Duration::from_secs(3);

/// While the group's membership is unread (no core runs, or it has not reported yet) the loop
/// looks again after this long: there is nobody to ask until it is.
const UNREAD_RETRY: Duration = Duration::from_secs(1);

/// The kv key of the Raft log's store that keeps [`Words`] across restarts (REVIEW28 B5-1): in
/// the log, which both log copies carry, so the words need no file of their own.
const PROTOCOLS_KEY: &str = "member_protocols";

/// How a member is asked which Raft protocol it speaks: its answer; none when it gave none.
type Asker = Box<dyn Fn(u64) -> BoxFuture<'static, Option<u32>> + Send + Sync>;

/// The ping of the cluster client, the way a node asks.
fn ping_asker(client: Arc<super::cluster::Client>) -> Asker {
    Box::new(move |id| {
        let client = client.clone();
        Box::pin(async move { client.ping(id).await.ok().map(|p| p.protocol) })
    })
}

/// What one member of the group last said it speaks, and the address it said it from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Word {
    pub protocol: u32,
    pub addr: String,
}

/// What this node knows of its group's membership (REVIEW28-delta X-DELTA-NODE-DATA-3). An empty
/// membership is not "a group of nobody": openraft's metrics hold an empty one until a core has
/// reported, and a node whose core did not start has none at all. Read as a group, it made the
/// protocol gate pass with no member to ask and made a round of questions drop every word the
/// node had kept (the members "left"), so the words of a node whose core could not start were
/// erased and the off-site restore fell back to the commit that leaves ST-34's window open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Membership {
    /// A running core reported a membership and it names this node: every member (voters and
    /// learners, each of which applies the log) with the address it has now.
    Read(BTreeMap<u64, String>),
    /// No membership was read: nothing is asked, no kept word is dropped, no gate opens.
    Unread(Unread),
}

/// Who votes in the group ([`RaftNode::voters`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Voters {
    /// Each of these sets decides by its own majority: one, or the old and the new one while the voters are being changed.
    Are(Vec<BTreeSet<u64>>),
    /// A core runs and knows of no voters, and this node was in no group before: a new one that no leader has added yet.
    Newcomer,
    /// A core runs and knows of no voters, though this node was in a group, or may have been: its log is lost, or the core has started
    /// just now and has not said them yet.
    NotSaid,
    /// No core runs here, so nobody was asked.
    NoCore,
}

/// Why no membership was read ([`Membership::Unread`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unread {
    /// No core runs here: the start failed and the node waits to start it again (B5-4).
    NoCore,
    /// A core runs and holds no membership: it has not reported yet (openraft's watch starts with
    /// an empty one), or this node has no log and no leader has added it.
    Empty,
    /// The membership the core holds does not name this node: it is not one of the group.
    NotAMember,
}

impl Unread {
    /// Why, for a refusal's text.
    pub(crate) fn why(self) -> &'static str {
        match self {
            Unread::NoCore => "no Raft core runs on this node",
            Unread::Empty => "its core has reported no membership yet",
            Unread::NotAMember => "the membership its core holds does not name this node",
        }
    }
}

impl Membership {
    /// The membership a core holds (`nodes`: id and address, voters and learners) for the node
    /// `me`, or why it is not one to act on.
    pub(crate) fn of(me: u64, nodes: BTreeMap<u64, String>) -> Membership {
        if nodes.is_empty() {
            Membership::Unread(Unread::Empty)
        } else if !nodes.contains_key(&me) {
            Membership::Unread(Unread::NotAMember)
        } else {
            Membership::Read(nodes)
        }
    }
}

/// The Raft protocol each member of the group last answered (REVIEW28 B5-1). The gate refuses an
/// entry a member could not read, and a member nobody heard speaks the base protocol: a leader
/// that had not heard a member that was down treated it as a base-protocol node for as long as it
/// was down (hours: a dead server stays a voter until `node replace`), and with it every
/// protocol 6 and 7 entry stayed off: request ids, paged purges, keep-k marks, the customers'
/// point-in-time restores. Now a member's word is kept until it says another, learned on every
/// node and kept across restarts, and a failed ping erases nothing. A member that left the group,
/// or answers from another address (a replacement took its id), starts unknown again, which is
/// judged only against a membership that was read ([`Membership`]). A member nobody ever heard
/// stays the base protocol: the gate never opens on a guess.
pub struct Words {
    kept: std::sync::Mutex<BTreeMap<u64, Word>>,
    log: LogStore,
    /// A round of questions has run and there was a member to ask.
    asked: AtomicBool,
    /// One round of questions at a time: the writes that find none asked wait for the one that
    /// runs, instead of each asking a member that is down (REVIEW28 B1-5).
    round: tokio::sync::Mutex<()>,
    /// When a refusal for a member nobody heard was last said (unix seconds).
    told_at: AtomicI64,
    /// A write found a member without a word: the loop asks now rather than at its next turn
    /// ([`MIN_ROUND_GAP`] still holds it back from asking more often).
    kick: Arc<tokio::sync::Notify>,
    /// When the last round of questions ended, whoever ran it.
    last_round: std::sync::Mutex<Option<tokio::time::Instant>>,
}

impl Words {
    /// The words the log's store kept; an unreadable value starts empty (the safe side: base).
    fn load(log: &LogStore) -> Words {
        let kept = match log.get_kv(PROTOCOLS_KEY) {
            Ok(Some(b)) => serde_json::from_slice::<BTreeMap<u64, Word>>(&b).unwrap_or_else(|e| {
                log::warn!(target: "azlin::raft", "the kept Raft protocols of the members do not read ({e}): they are asked again");
                BTreeMap::new()
            }),
            Ok(None) => BTreeMap::new(),
            Err(e) => {
                log::warn!(target: "azlin::raft", "the kept Raft protocols of the members do not read ({e}): they are asked again");
                BTreeMap::new()
            }
        };
        Words {
            kept: std::sync::Mutex::new(kept),
            log: log.clone(),
            asked: AtomicBool::new(false),
            round: tokio::sync::Mutex::new(()),
            told_at: AtomicI64::new(0),
            kick: Arc::new(tokio::sync::Notify::new()),
            last_round: std::sync::Mutex::new(None),
        }
    }

    /// A round just ended.
    fn round_ended(&self) {
        *self.last_round.lock().unwrap_or_else(|p| p.into_inner()) =
            Some(tokio::time::Instant::now());
    }

    /// How much longer until a round may start: none once [`MIN_ROUND_GAP`] has passed since the
    /// last one (or none ran).
    fn hold(&self) -> Option<Duration> {
        let last = (*self.last_round.lock().unwrap_or_else(|p| p.into_inner()))?;
        MIN_ROUND_GAP
            .checked_sub(last.elapsed())
            .filter(|left| !left.is_zero())
    }

    /// `id` answered `said` from `addr`: its word, up or down (an operator's rollback is followed
    /// by the member's next answer). No answer changes nothing. Whether a word changed.
    fn learn(&self, id: u64, addr: &str, said: Option<u32>) -> bool {
        let Some(protocol) = said else {
            return false;
        };
        let word = Word {
            protocol,
            addr: addr.to_string(),
        };
        let mut kept = self.kept.lock().unwrap_or_else(|p| p.into_inner());
        if kept.get(&id) == Some(&word) {
            return false;
        }
        kept.insert(id, word);
        true
    }

    /// What `id` last said, only when it said it from `addr`, the address it has in the
    /// membership now.
    pub fn word(&self, id: u64, addr: &str) -> Option<u32> {
        let kept = self.kept.lock().unwrap_or_else(|p| p.into_inner());
        kept.get(&id).filter(|w| w.addr == addr).map(|w| w.protocol)
    }

    /// Drops the words of ids that left the membership. Whether any went.
    fn retain(&self, members: &BTreeMap<u64, String>) -> bool {
        let mut kept = self.kept.lock().unwrap_or_else(|p| p.into_inner());
        let before = kept.len();
        kept.retain(|id, _| members.contains_key(id));
        kept.len() != before
    }

    fn snapshot(&self) -> BTreeMap<u64, Word> {
        self.kept.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Writes the words to the log's store, off the runtime's workers. A failure is said and the
    /// words stay in memory: a restart before the next good write asks again.
    async fn persist(&self) {
        let Ok(bytes) = serde_json::to_vec(&self.snapshot()) else {
            return;
        };
        let log = self.log.clone();
        match tokio::task::spawn_blocking(move || log.set_kv(PROTOCOLS_KEY, &bytes)).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                log::warn!(target: "azlin::raft", "the Raft protocols of the members were not kept ({e}): after a restart they are asked again")
            }
            Err(e) => log::warn!(target: "azlin::raft", "keeping the Raft protocols: {e}"),
        }
    }
}

/// How long the first start of a core may take before the node stays up without one and
/// tries again: `Raft::new` can wait inside openraft's start for a snapshot that has no room.
const START_WAIT: Duration = Duration::from_secs(60);
/// What a call that needs the core answers while none runs.
const NO_CORE: &str = "this node's Raft is not running";
/// The first pause before a stopped core starts again; it doubles up to [`RESTART_MAX`] while
/// the core keeps stopping, so writes come back within half a minute of the cause going away.
const RESTART_FIRST: Duration = Duration::from_secs(2);
const RESTART_MAX: Duration = Duration::from_secs(30);
/// A core that ran this long without stopping starts the pauses from the first again.
const RESTART_CALM: Duration = Duration::from_secs(600);
/// A core that keeps stopping says so at most this often (the first stop always).
const RESTART_TELL: Duration = Duration::from_secs(600);

/// Below this much free space on meta.db's filesystem the node logs nothing new: an entry it
/// could not apply there would stop its core (B02). Such a write is refused for now (503) and
/// the node goes on serving reads (M57).
///
/// The margin holds for EVERY entry: a delete has no reserve of its own, nor has the housekeeping
/// that frees rows (REVIEW28 LANE-2-6, decided). A delete is a Raft entry that writes, a tombstone
/// and its WAL frames, and an entry that cannot apply stops the core; it frees no metadata space
/// (the tombstone keeps its row for the retention days), and the entries that do free rows (a
/// retention or purge page, `GcDone`) write more than a delete does. A disk this full is the
/// critical page `meta-disk-full`, and its remedy is the operator's, not a customer's deletes.
pub(crate) const META_FREE_MIN: u64 = 8 << 20;

/// What a filesystem has left for new files: the free bytes, and the free inodes where the
/// filesystem counts them (REVIEW28 B5-3: a snapshot is a new file of the size of meta.db).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Room {
    pub bytes: azlin_proto::units::ByteSize,
    /// None where the filesystem reports no inode count (it makes them as it needs them).
    pub inodes: Option<u64>,
}

/// The room on the filesystem `dir` is on; none where that cannot be told.
pub(crate) fn room(dir: &std::path::Path) -> Option<Room> {
    #[cfg(unix)]
    {
        let st = rustix::fs::statvfs(dir).ok()?;
        Some(Room {
            bytes: azlin_proto::units::ByteSize::new(st.f_bavail.saturating_mul(st.f_frsize)),
            inodes: (st.f_files > 0).then_some(st.f_favail),
        })
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        None
    }
}

/// The free bytes of the filesystem `dir` is on; none where that cannot be told.
fn free_bytes(dir: &std::path::Path) -> Option<u64> {
    room(dir).map(|r| r.bytes.get())
}

/// The most chunk refs one entry may carry: 8 GiB of object at 4 MiB a chunk, about 1 MB encoded.
/// With [`RaftNode::config`]'s 64 entries per append, an append stays within the cluster's body
/// cap.
pub const MAX_CHUNKS_PER_ENTRY: usize = 2048;

/// The chunk refs an entry carries.
pub fn entry_chunks(req: &RaftRequest) -> usize {
    match req {
        RaftRequest::Put { meta, .. } | RaftRequest::Commit { meta, .. } => meta.chunks.len(),
        RaftRequest::PartPut { part, .. } | RaftRequest::PartCommit { part, .. } => {
            part.chunks.len()
        }
        RaftRequest::Charged { inner, .. }
        | RaftRequest::PutIfMoved { inner }
        | RaftRequest::PutIfAbsent { inner }
        | RaftRequest::Asked { inner, .. }
        | RaftRequest::Proposed { inner, .. } => entry_chunks(inner),
        RaftRequest::Registry { objects, .. } => match objects {
            Some(objects) => entry_chunks(objects),
            None => 0,
        },
        RaftRequest::Batch { requests } => requests
            .iter()
            .map(entry_chunks)
            .fold(0, usize::saturating_add),
        // no arm for "everything else": a new request that carries chunks has to be counted here
        RaftRequest::Delete { .. }
        | RaftRequest::DeleteMoved { .. }
        | RaftRequest::MultipartCreate { .. }
        | RaftRequest::MultipartComplete { .. }
        | RaftRequest::MultipartAbort { .. }
        | RaftRequest::BucketPurge { .. }
        | RaftRequest::PurgeBucketPage { .. }
        | RaftRequest::Restore { .. }
        | RaftRequest::RestorePage { .. }
        | RaftRequest::Retention { .. }
        | RaftRequest::RetentionPage { .. }
        | RaftRequest::SessionOpen { .. }
        | RaftRequest::SessionAbort { .. }
        | RaftRequest::PieceRelocated { .. }
        | RaftRequest::PieceMissing { .. }
        | RaftRequest::ColdMoved { .. }
        | RaftRequest::Liveness { .. }
        | RaftRequest::DrainAdvice { .. }
        | RaftRequest::GcDone { .. }
        | RaftRequest::FoundGroup { .. }
        | RaftRequest::Noop => 0,
    }
}

/// Whether `req` is small enough for one entry. A bigger request is refused before it reaches the
/// log.
pub fn entry_fits(req: &RaftRequest) -> bool {
    entry_chunks(req) <= MAX_CHUNKS_PER_ENTRY
}

/// The file every data disk of a node gets once the node is in a metadata group: its log may be
/// lost (the disk that held it did not mount, died, or was pulled), but the other disks still
/// say the group existed (R01).
pub const GROUP_MARK: &str = "azlin-meta-group";

/// Whose a group mark is: the node it names ([`mark_group`] writes `{"node": N, "since": T}`;
/// a mark from before says "node N is in a metadata group since T"). None when it does not say:
/// such a mark counts as this node's (refusing is the safe side).
pub fn mark_owner(text: &str) -> Option<u64> {
    #[derive(serde::Deserialize)]
    struct Mark {
        node: u64,
    }
    if let Ok(m) = serde_json::from_str::<Mark>(text) {
        return Some(m.node);
    }
    text.trim()
        .strip_prefix("node ")?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// What the data disks say of node `me` having been in a metadata group before ([`earlier_group`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Earlier {
    /// Every data disk was looked at and none says the node was in a group.
    Never,
    /// A disk says it was (what it carries).
    Was(String),
    /// A disk could not be looked at (its stat failed: EIO, EACCES) and none says it was: whether the
    /// node was in a group is NOT known, and an unknown is no "never" - an empty log on a node that was
    /// in a group is a missing log, and a new group beside it would take writes that vanish when the old
    /// log comes back (X-DELTA-INTEGRITY3-12).
    Unknown(String),
}

impl Earlier {
    /// The node forms no new group: it was in one, or may have been.
    pub fn refuses(&self) -> bool {
        !matches!(self, Earlier::Never)
    }

    /// What it was that made the node refuse, in words (an empty string for [`Earlier::Never`]).
    pub fn why(&self) -> &str {
        match self {
            Earlier::Never => "",
            Earlier::Was(w) | Earlier::Unknown(w) => w,
        }
    }
}

/// What says node `me` was in a metadata group before, when its Raft log is empty: a data disk
/// with its group mark, or one with shard volumes (only a running group writes shards). `Never`
/// for a node that never was. A disk whose mark names another node was moved here from it: that
/// node's group and shards say nothing about this one (DURABLE27 round 2: such a disk refused a
/// new group for good). A disk that cannot be looked at is [`Earlier::Unknown`] unless another disk says
/// the node was in a group: a failed stat is not "no mark here" ([`crate::util::present::present`]).
pub fn earlier_group(data_dirs: &[std::path::PathBuf], me: u64) -> Earlier {
    let mut unknown: Option<String> = None;
    for d in data_dirs {
        let mark = d.join(GROUP_MARK);
        match crate::util::present::present(&mark) {
            Ok(true) => {
                let owner = crate::util::safe_fs::read_regular_string(&mark, 4096)
                    .ok()
                    .and_then(|t| mark_owner(&t));
                match owner {
                    Some(n) if n != me => {
                        log::warn!(target: "azlin::bootstrap", "{} carries the group mark of node {n}, not of this node {me}: a disk moved here; it says nothing about this node's group", d.display());
                        continue;
                    }
                    _ => return Earlier::Was(format!("{} carries {GROUP_MARK}", d.display())),
                }
            }
            Ok(false) => {}
            Err(e) => {
                unknown.get_or_insert(format!("{}: {e}", mark.display()));
                continue;
            }
        }
        let shards = d.join(crate::s3d::store::shard::volume::SHARD_DIR);
        match crate::s3d::store::shard::volume::volume_numbers(&shards) {
            Ok(v) if !v.is_empty() => {
                return Earlier::Was(format!("{} holds shard volumes", shards.display()))
            }
            Ok(_) => {}
            Err(e) => {
                unknown.get_or_insert(format!("{}: {e}", shards.display()));
            }
        }
    }
    match unknown {
        Some(why) => Earlier::Unknown(why),
        None => Earlier::Never,
    }
}

/// Marks every data disk as one of a node in a metadata group ([`GROUP_MARK`]). A disk that
/// cannot take the mark is logged; the others still carry it. A disk whose mark cannot be looked
/// at is not written over: it may carry one (another node's, or this one's), and a failed stat is
/// not "none yet" (X-DELTA-INTEGRITY3-12).
pub fn mark_group(data_dirs: &[std::path::PathBuf], node: u64) {
    for d in data_dirs {
        let p = d.join(GROUP_MARK);
        match crate::util::present::present(&p) {
            Ok(true) => continue,
            Ok(false) => {}
            Err(e) => {
                log::warn!(target: "azlin::bootstrap", "{}: not marked, it cannot be looked at: {e}", p.display());
                continue;
            }
        }
        let body = serde_json::json!({ "node": node, "since": crate::util::now() }).to_string();
        if let Err(e) = crate::util::durable::DurableFile::new(&p).replace(body.as_bytes()) {
            log::warn!(target: "azlin::bootstrap", "{}: {e}", p.display());
        }
    }
}

/// What a node whose Raft log is empty does at start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bootstrap {
    /// Every other member answered and none has a log: this is a new block, form it (every
    /// founding node writes the same membership at log id 0).
    Initialize,
    /// A peer already runs the block: wait until its leader adds this node (`membership_loop`).
    /// Initializing here would write a second history at log id 0 and start an election.
    Join,
    /// A member did not answer: it may hold the block's history, so wait for it.
    Wait,
    /// Every member is pristine, but this node was in a group before ([`earlier_group`]): its
    /// log is missing, not new. Forming a group would take writes into an empty one that vanish
    /// when the old log comes back; the node refuses and says so until the log is back or
    /// restored.
    Refuse,
}

/// A peer's Raft state from `/rpc/ping`, for [`bootstrap_decision`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerRaft {
    /// The peer's current term. 0 if it never voted.
    pub term: u64,
    /// The last log index the peer applied. 0 if its log is empty.
    pub applied: u64,
    /// Whether the peer knows a leader.
    pub has_leader: bool,
}

impl PeerRaft {
    /// No vote, no log, no leader: a node that never was in a running block.
    pub fn pristine(&self) -> bool {
        self.term == 0 && self.applied == 0 && !self.has_leader
    }

    /// The Raft state a peer's ping carries; none when the peer has no core: it answers with the
    /// empty term, applied index and leader of a core that is not there, which is not what a node
    /// that never had a log has. Such a peer did not answer, as far as [`bootstrap_decision`] is
    /// concerned: it may hold the block's history, so a newcomer waits for it instead of forming
    /// a second group beside it (REVIEW28-delta X-DELTA-NODE-DATA-10).
    pub fn of(ping: &azlin_proto::rpc::Ping) -> Option<PeerRaft> {
        ping.core.then(|| PeerRaft {
            term: ping.term,
            applied: ping.applied,
            has_leader: ping.leader.is_some(),
        })
    }
}

/// Decides what a node with an empty log does at start. `members` counts the block's node rows,
/// and `me_in_members` says whether this node is among them. `answers` has one entry per other
/// member, None when it did not answer.
///
/// A new block forms only when every member answered and none has a log. One peer with a log
/// means the block already runs, and this node must wait to be added. A member that does not
/// answer may be the one that runs it (a block that grows from one server: its founder busy with
/// the membership change), so a majority of pristine answers is not enough: two newcomers would
/// form a second history with the founder as a voter.
///
/// `earlier` is [`Earlier::refuses`] of [`earlier_group`]: a node that was in a group, or may have
/// been, never forms a new one.
pub fn bootstrap_decision(
    members: usize,
    me_in_members: bool,
    answers: &[Option<PeerRaft>],
    earlier: bool,
) -> Bootstrap {
    if !me_in_members {
        return Bootstrap::Join;
    }
    if answers.iter().flatten().any(|p| !p.pristine()) {
        return Bootstrap::Join;
    }
    let answered = 1 + answers.iter().flatten().count();
    if answered < members {
        Bootstrap::Wait
    } else if earlier {
        Bootstrap::Refuse
    } else {
        Bootstrap::Initialize
    }
}

/// The node_config knob (`azctl node-config raft_snapshot_every_entries 20000`) that sets how many
/// log entries pass between two snapshots of the metadata (X-OFFSITE2-5). The node reads it when it
/// starts: openraft's configuration is static, so a changed value takes effect at the next start.
pub const SNAPSHOT_ENTRIES_KEY: &str = "raft_snapshot_every_entries";
/// The default of [`SNAPSHOT_ENTRIES_KEY`]: the cadence the node has always had. A snapshot copies
/// meta.db, so it is not cheap; at a quiet cluster's traffic it is weeks, which is why the off-site
/// copier asks for a snapshot of its own once a day (offsite.rs `SNAPSHOT_EVERY`).
pub const SNAPSHOT_ENTRIES: u64 = 50_000;
/// The fewest entries the knob accepts: a snapshot every few entries would copy meta.db all day.
pub const SNAPSHOT_ENTRIES_MIN: u64 = 1_000;
/// The most entries the knob accepts: a log that long fills the metadata disk.
pub const SNAPSHOT_ENTRIES_MAX: u64 = 1_000_000;

/// The cadence the knob's value says and, when the value is refused, the sentence that says so: none
/// is the default; a value that is no whole number, or lies outside
/// [`SNAPSHOT_ENTRIES_MIN`]..=[`SNAPSHOT_ENTRIES_MAX`], is refused and the default stands (a knob is
/// never half read, and a typo does not stop the node starting).
pub fn snapshot_cadence(value: Option<&str>) -> (u64, Option<String>) {
    let Some(raw) = value else {
        return (SNAPSHOT_ENTRIES, None);
    };
    match raw.trim().parse::<u64>() {
        Ok(n) if (SNAPSHOT_ENTRIES_MIN..=SNAPSHOT_ENTRIES_MAX).contains(&n) => (n, None),
        _ => (
            SNAPSHOT_ENTRIES,
            Some(format!(
                "node_config {SNAPSHOT_ENTRIES_KEY} is {raw:?}: a whole number from {SNAPSHOT_ENTRIES_MIN} to {SNAPSHOT_ENTRIES_MAX} is read, so the default of {SNAPSHOT_ENTRIES} entries stands"
            )),
        ),
    }
}

impl RaftNode {
    /// Election timeout 1.5-3 s, heartbeat 500 ms. Tests may shorten them. A snapshot every
    /// [`SNAPSHOT_ENTRIES`] entries; [`RaftNode::config_with`] takes the knob's value.
    pub fn config(fast: bool) -> Config {
        RaftNode::config_with(fast, SNAPSHOT_ENTRIES)
    }

    /// [`RaftNode::config`] with a snapshot every `snapshot_every` entries ([`snapshot_cadence`] reads
    /// the knob).
    pub fn config_with(fast: bool, snapshot_every: u64) -> Config {
        let (hb, min, max) = if fast {
            (150, 450, 900)
        } else {
            (500, 1500, 3000)
        };
        Config {
            cluster_name: "azlin".into(),
            heartbeat_interval: hb,
            election_timeout_min: min,
            election_timeout_max: max,
            // a follower that catches up from a large meta.db copies, checks and hashes the file
            // before it answers the last chunk: 60 s timed out the leader's chunk from about 2-3 GB
            // and the whole snapshot went again (REVIEW28 B5-2). openraft's `Config` is static, so
            // this is the longest; a refused connection still returns at once, the long value only
            // bounds a follower that hangs.
            install_snapshot_timeout: 600_000,
            // At most 64 entries of at most MAX_CHUNKS_PER_ENTRY refs per append, so an append
            // fits the cluster's body cap.
            max_payload_entries: 64,
            // A snapshot every 50k entries by default, since each one copies meta.db
            // ([`SNAPSHOT_ENTRIES_KEY`]). A follower more than twice that behind gets the snapshot
            // (100k by default), a nearer one the log.
            snapshot_policy: openraft::SnapshotPolicy::LogsSinceLast(snapshot_every),
            replication_lag_threshold: snapshot_every.saturating_mul(2).max(100_000),
            max_in_snapshot_log_to_keep: 1000,
            purge_batch_size: 256,
            // openraft's own defaults, written out: its `Default` runs clap's parser, which
            // links clap into the image for nothing
            snapshot_max_chunk_size: 3 * 1024 * 1024,
            #[allow(deprecated)]
            send_snapshot_timeout: 0,
            enable_tick: true,
            enable_heartbeat: true,
            enable_elect: true,
        }
    }

    /// Starts the node `id`. Until [`RaftNode::time`] was told whom to ask, this server does not know what time it is, and logs no entry
    /// that deletes by it.
    pub async fn start(
        id: u64,
        config: Config,
        net: network::Factory,
        log: LogStore,
        sm: StateMachine,
    ) -> Result<Arc<RaftNode>, String> {
        let time = TimeKeeper::of_this_server(id);
        RaftNode::start_with(id, config, net, log, sm, time).await
    }

    /// [`RaftNode::start`] with the clocks of a test.
    async fn start_with(
        id: u64,
        config: Config,
        net: network::Factory,
        log: LogStore,
        sm: StateMachine,
        time: Arc<TimeKeeper>,
    ) -> Result<Arc<RaftNode>, String> {
        let config = Arc::new(config.validate().map_err(|e| e.to_string())?);
        let net = network::Links {
            factory: net,
            time: time.clone(),
        };
        // the fast (test) timings restart fast too
        let first = if config.heartbeat_interval < 500 {
            Duration::from_millis(100)
        } else {
            RESTART_FIRST
        };
        // a node whose log holds no vote waits two election timeouts before it votes: a
        // leader of a term it voted in before it lost its log reaches it by then (R37)
        let no_votes_until = matches!(log.get_kv("vote"), Ok(None)).then(|| {
            tokio::time::Instant::now() + Duration::from_millis(2 * config.election_timeout_max)
        });
        let started = match tokio::time::timeout(
            START_WAIT,
            Raft::new(id, config.clone(), net.clone(), log.clone(), sm.clone()),
        )
        .await
        {
            Ok(Ok(r)) => Ok(r),
            Ok(Err(e)) => Err(e.to_string()),
            Err(_) => Err(format!("it did not start within {START_WAIT:?}")),
        };
        let (raft, start_error) = match started {
            Ok(r) => (Some(r), None),
            Err(e) => {
                crate::event!(
                    log::Level::Error,
                    "meta_corrupt",
                    "this node's Raft did not start: {e}; the node stays up and tries again in {:.1} s",
                    first.as_secs_f32()
                );
                (None, Some(e))
            }
        };
        let queue = batch::Queue::new().map_err(|e| e.to_string())?;
        let words = Words::load(&log);
        let asker = std::sync::RwLock::new(ping_asker(net.factory.client.clone()));
        let node = Arc::new(RaftNode {
            raft: std::sync::RwLock::new(raft),
            last_start_error: std::sync::Mutex::new(start_error),
            id,
            config,
            net,
            log,
            sm,
            stopping: AtomicBool::new(false),
            full_told: AtomicBool::new(false),
            upgrade_pending: AtomicBool::new(false),
            heard: std::sync::Mutex::default(),
            queue,
            turn: tokio::sync::Mutex::new(()),
            time,
            refused_entry: AtomicU64::new(0),
            taken: std::sync::Mutex::default(),
            silent: AtomicBool::new(false),
            words,
            asker,
            no_votes_until,
        });
        node.queue.start(Arc::downgrade(&node));
        tokio::spawn(keep_running(Arc::downgrade(&node), first));
        tokio::spawn(protocol_loop(
            Arc::downgrade(&node),
            node.words.kick.clone(),
        ));
        tokio::spawn(watch_the_clock(Arc::downgrade(&node)));
        Ok(node)
    }

    /// A test's script in place of the ping.
    #[cfg(test)]
    pub(crate) fn set_asker(&self, script: impl Fn(u64) -> Option<u32> + Send + Sync + 'static) {
        *self.asker.write().unwrap_or_else(|p| p.into_inner()) =
            Box::new(move |id| Box::pin(std::future::ready(script(id))));
    }

    /// The running core's openraft handle (the Raft RPCs go straight to it); none while no core
    /// runs (a start that failed): then the node answers as one whose core stopped.
    pub fn handle(&self) -> Option<Raft<TypeConfig>> {
        self.raft.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// What this server knows about the time. [`TimeKeeper::begin`] says whom it asks; [`TimeKeeper::now`] is asked before this server
    /// deletes something of its own by its clock.
    pub fn time(&self) -> &Arc<TimeKeeper> {
        &self.time
    }

    /// A readiness `reason` with why no core runs, where none does: the operator reads it in
    /// `/admin/status` (the authenticated route; `/health` stays the plain reason) and not only
    /// in the one `meta_corrupt` event the failed start raised (REVIEW28-delta X-DELTA-NODE-DATA-10).
    /// An entry that this node leaves alone is named as well: "entry 50 (1f0c22ab) stopped this server
    /// 3 times", with the order that looks whether it can be passed over.
    pub fn explained(&self, reason: String) -> String {
        let reason = match self.sm.stops().and_then(stops::Stops::stuck) {
            Some(stuck) => format!("{reason}; {stuck}"),
            None => reason,
        };
        match self.last_start_error() {
            Some(why) => format!("{reason}; this node's Raft core is not running: {why}"),
            None => reason,
        }
    }

    /// Why the last start of a core failed; none while a core runs.
    pub fn last_start_error(&self) -> Option<String> {
        self.last_start_error
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn set_start_error(&self, e: Option<String>) {
        *self
            .last_start_error
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = e;
    }

    /// Starts a new core in place of one that stopped, as a restart of the node would: the old
    /// one is shut down, its state machine fenced (a batch its worker still had queued never
    /// applies after the new core read where meta.db stands), the log's copies opened again (a
    /// copy a full or failing disk left out comes back when it can), then a core over the same
    /// log and meta.db, which goes on from `applied`.
    async fn restart(&self) -> Result<(), String> {
        if let Some(old) = self.handle() {
            let _ = old.shutdown().await;
        }
        let sm = self.sm.fenced().await;
        if let Err(e) = self.log.reopen() {
            log::warn!(target: "azlin::raft", "the Raft log's copies did not open again ({e}); the core starts on them as they are");
        }
        let started = tokio::time::timeout(
            START_WAIT,
            Raft::new(
                self.id,
                self.config.clone(),
                self.net.clone(),
                self.log.clone(),
                sm,
            ),
        )
        .await;
        let raft = match started {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                self.set_start_error(Some(e.to_string()));
                // the stopped core's handle goes: the node answers as one without a core
                *self.raft.write().unwrap_or_else(|p| p.into_inner()) = None;
                return Err(e.to_string());
            }
            Err(_) => {
                let why = format!("it did not start within {START_WAIT:?}");
                self.set_start_error(Some(why.clone()));
                *self.raft.write().unwrap_or_else(|p| p.into_inner()) = None;
                return Err(why);
            }
        };
        self.set_start_error(None);
        *self.raft.write().unwrap_or_else(|p| p.into_inner()) = Some(raft);
        Ok(())
    }

    /// Whether this node has a vote or a log (openraft's `is_initialized`).
    pub async fn is_initialized(&self) -> Result<bool, String> {
        match self.handle() {
            Some(raft) => raft.is_initialized().await.map_err(|e| e.to_string()),
            // no core: the log says whether this node ever had a vote, so a node that holds a
            // group's history is not taken for a new one
            None => Ok(!matches!(self.log.get_kv("vote"), Ok(None))),
        }
    }

    /// Initializes a new block with these voters, or does nothing if this node is initialized
    /// already. Call it only when [`bootstrap_decision`] says [`Bootstrap::Initialize`].
    pub async fn initialize(&self, members: BTreeMap<u64, BasicNode>) -> Result<(), String> {
        let Some(raft) = self.handle() else {
            return Err(NO_CORE.into());
        };
        match raft.is_initialized().await {
            Ok(true) => Ok(()),
            Ok(false) => match raft.initialize(members).await {
                Ok(()) => Ok(()),
                Err(RaftError::APIError(openraft::error::InitializeError::NotAllowed(_))) => Ok(()),
                Err(e) => Err(e.to_string()),
            },
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn metrics(&self) -> Metrics {
        self.metrics_and_core().0
    }

    /// The metrics of the running core, and that one runs; none running: the initial metrics (no
    /// leader, so the node is not ready) and `false`. One look at the handle, so the two are of
    /// the same core.
    fn metrics_and_core(&self) -> (Metrics, bool) {
        match self.handle() {
            Some(raft) => (raft.metrics().borrow().clone(), true),
            None => (Metrics::new_initial(self.id), false),
        }
    }

    pub async fn leader(&self) -> Option<u64> {
        self.handle()?.current_leader().await
    }

    #[allow(deprecated)]
    pub async fn is_leader(&self) -> bool {
        match self.handle() {
            // the question itself would keep the lead ([`Silence`])
            Some(_) if self.silent.load(Ordering::Acquire) => false,
            Some(raft) => raft.is_leader().await.is_ok(),
            None => false,
        }
    }

    /// Proposes at this node (must be the leader) and waits for the apply result. An entry that
    /// needs a newer Raft protocol than every member speaks is refused for now ([`Self::gate`]).
    #[allow(clippy::result_large_err)] // openraft's error types, as they come
    pub async fn propose_to_log(&self, req: RaftRequest) -> Result<RaftResponse, ProposeError> {
        self.propose_with_room(req, free_bytes).await
    }

    /// [`Self::propose_to_log`] with the free bytes of a directory told by `free_of`: the
    /// filesystem's, or a test's own (a full disk).
    #[allow(clippy::result_large_err)] // openraft's error types, as they come
    async fn propose_with_room(
        &self,
        req: RaftRequest,
        free_of: impl Fn(&std::path::Path) -> Option<u64>,
    ) -> Result<RaftResponse, ProposeError> {
        if let Some(free) = self
            .sm
            .db_path
            .parent()
            .and_then(free_of)
            .filter(|f| *f < META_FREE_MIN)
        {
            let why = format!(
                "the metadata disk is full ({free} bytes free at {}): nothing new is logged until there is room (this node leads its group, so the whole group takes no new writes until there is room here or another node leads)",
                self.sm.db_path.display()
            );
            if self.full_told.swap(true, Ordering::Relaxed) {
                log::warn!(target: "azlin::raft", "{why}");
            } else {
                crate::event!(log::Level::Error, "disk_full", "{why}");
            }
            return Err(ProposeError::NotProposed(why));
        }
        self.full_told.store(false, Ordering::Relaxed);
        self.gate(&req).await.map_err(ProposeError::NotProposed)?;
        self.time_gate(&req).await?;
        match batch::way_of(&req)? {
            batch::Way::Together(place) => self.queue.write(req, place, PROPOSE_WAIT).await,
            batch::Way::Alone => {
                let answers = self.log_tried(vec![vec![req]]).await;
                let answer = answers.into_iter().flatten().next();
                answer.unwrap_or_else(|| Err(batch::no_answer()))
            }
        }
    }

    /// An entry that deletes many things because time went by waits until the time is certain: the clock of this server, those of most
    /// voters and the date in the entry have to fit what the signed time servers say. Every other entry passes.
    ///
    /// All entries come through here, so there is no way past it. Example: the leader's clock was set to next year. The tick that ends
    /// kept versions hears "not logged", and the versions stay. An upload in the same second is logged.
    #[allow(clippy::result_large_err)] // openraft's error types, as they come
    async fn time_gate(&self, req: &RaftRequest) -> Result<(), ProposeError> {
        let (kind, up_to) = match deletes(req) {
            Deletes::NotByTime => return Ok(()),
            Deletes::ByTime { kind, up_to } => (kind, up_to),
        };
        self.permit(kind, up_to).await?;
        Ok(())
    }

    /// The time that goes into the next entry, and whether the group is sure of it ([`clock::stamps`]). Only the leader makes it.
    ///
    /// A new leader first applies its whole log: no entry may be earlier than the ones of the leaders before it. That is once in each term.
    ///
    /// # Errors
    ///
    /// Another server leads, or [`ProposeError::NotProposed`]: too few voters answer, so the entry could not count anyway.
    #[allow(clippy::result_large_err)] // openraft's error types, as they come
    pub async fn stamp(&self) -> Result<Stamp, ProposeError> {
        let deadline = tokio::time::Instant::now() + COPY_WAIT;
        loop {
            let (term, voters) = self.term_that_i_lead()?;
            if !self.time.holds_office(term) {
                self.caught_up().await?;
                let last = self.sm.read(|db| db.leader_time()).await.map_err(|why| {
                    ProposeError::NotProposed(format!(
                        "the leader cannot read the time of the last entry: {why}"
                    ))
                })?;
                let last = LeaderTime::from_secs(u64::try_from(last).unwrap_or(0));
                self.time.take_office(term, last);
            }
            let why = match self.time.stamp(term, &voters) {
                Ok(stamp) => return Ok(stamp),
                Err(why) => why,
            };
            match why {
                // the next heartbeat brings their word, or another server leads by then
                NoStamp::NotInOffice | NoStamp::TooFewAnswer { .. }
                    if tokio::time::Instant::now() < deadline =>
                {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                NoStamp::NotInOffice | NoStamp::TooFewAnswer { .. } | NoStamp::Voters(_) => {
                    return Err(ProposeError::NotProposed(format!(
                        "there is no time for the entry: {why}"
                    )));
                }
            }
        }
    }

    /// The latest time on which the servers agree: the one of now, or the last one before it while they are not sure of that.
    ///
    /// A wait that ends without an entry of its own ends by this time. Example: after a lockdown no file is deleted for two days. While the
    /// servers cannot agree on the time the two days are not over.
    ///
    /// # Errors
    ///
    /// The same as for [`RaftNode::stamp`], or the database does not say it.
    #[allow(clippy::result_large_err)] // openraft's error types, as they come
    pub async fn agreed_now(&self) -> Result<LeaderTime, ProposeError> {
        let stamp = self.stamp().await?;
        match stamp.sure {
            Sure::Agreed => Ok(stamp.time),
            Sure::NotAgreed => {
                let logged = self.sm.read(|db| db.agreed_time()).await.map_err(|why| {
                    ProposeError::NotProposed(format!(
                        "the leader cannot read the last time on which the servers agreed: {why}"
                    ))
                })?;
                Ok(logged.max(self.time.last_agreed()))
            }
        }
    }

    /// The time for a paper that this server signs now, and for no other question ([`TimeKeeper::to_sign`]).
    ///
    /// # Errors
    ///
    /// This server signs none now, and whoever wants one asks again.
    pub fn time_to_sign(&self) -> Result<LeaderTime, NotSigned> {
        match self.term_that_i_lead() {
            Ok((term, voters)) => self.time.to_sign(Leads::Me {
                term,
                voters: &voters,
            }),
            Err(_) => self.time.to_sign(Leads::NotMe),
        }
    }

    /// Looks whether another server should lead, because the clock of this one has been wrong for a minute, and lets one take over.
    ///
    /// While the clock of the leader is wrong the time of the group stands still: every wait ends late. A server with a good clock makes it
    /// go on. This server says no more heartbeats until another one leads, and no entry is on its way in the meantime.
    async fn look_who_should_lead(&self) -> HandedOver {
        let (term, voters) = match self.term_that_i_lead() {
            Ok(led) => led,
            // it does not lead
            Err(_) => return HandedOver::Not,
        };
        // when nobody writes, nobody asks for a time either
        if self.stamp().await.is_err() {
            return HandedOver::Not;
        }
        let (to, why) = match self.time.leadership(term, &voters) {
            Leadership::Keep => return HandedOver::Not,
            Leadership::HandOver { to, why } => (to, why),
        };
        let Some(raft) = self.handle() else {
            return HandedOver::Not;
        };
        // who holds the turn logs alone: the entries before this are applied, and the next ones go to the new leader
        let Ok(_turn) = tokio::time::timeout(PROPOSE_WAIT, self.turn.lock()).await else {
            return HandedOver::Not;
        };
        log::warn!(target: "azlin::time", "server {} leads no longer, because of its clock ({why}). Server {to} has a good one", self.id);
        let silence = Silence::begin(&raft, &self.silent);
        // the others stand for election when they have heard no leader for that long
        let long = Duration::from_millis(self.config.election_timeout_max.saturating_mul(4));
        let another = |m: &Metrics| m.current_leader != Some(self.id);
        let led = raft
            .wait(Some(long))
            .metrics(another, "another server leads")
            .await;
        drop(silence);
        match led {
            Ok(_) => HandedOver::Done,
            Err(why) => {
                log::warn!(target: "azlin::time", "no other server took over: {why}");
                HandedOver::NobodyCame
            }
        }
    }

    /// Asks before many things are deleted because time went by. `up_to` is the latest date by which something goes. The permit is good for
    /// some minutes ([`TimeKeeper::permit`]).
    ///
    /// Example: Anna deleted her account two weeks ago, and it has a million files. The leader asks once and then writes the entries that
    /// take her files away, 500 rows each. While the time is not certain her files stay.
    ///
    /// # Errors
    ///
    /// Another server leads, or [`ProposeError::NotProposed`]: the deletion waits, and the text says why.
    #[allow(clippy::result_large_err)] // openraft's error types, as they come
    pub async fn permit(
        &self,
        kind: MassKind,
        up_to: LeaderTime,
    ) -> Result<Arc<MassPermit>, ProposeError> {
        let (_, voters) = self.term_that_i_lead()?;
        let permit = self.time.permit(kind, &voters, up_to).await;
        permit.map_err(|why| {
            ProposeError::NotProposed(format!(
                "it deletes what is older than a date, and the time is not certain, so it waits: {why}"
            ))
        })
    }

    /// The term, and who votes, when this server leads. While the voters change these are two sets. Only the leader hears the clocks of the
    /// others.
    #[allow(clippy::result_large_err)] // openraft's error types, as they come
    fn term_that_i_lead(&self) -> Result<(u64, Vec<BTreeSet<u64>>), ProposeError> {
        let Some(raft) = self.handle() else {
            return Err(ProposeError::NotProposed(NO_CORE.into()));
        };
        let metrics = raft.metrics();
        let metrics = metrics.borrow();
        if metrics.current_leader != Some(self.id) {
            return Err(ProposeError::NotLeader(metrics.current_leader));
        }
        let membership = metrics.membership_config.membership();
        Ok((metrics.current_term, membership.get_joint_config().clone()))
    }

    /// Tries `entries` on this server's own copy, logs what passed, one entry behind the other, and gives every request its
    /// answer: one list for each entry.
    async fn log_tried(&self, entries: Vec<Vec<RaftRequest>>) -> Vec<Vec<batch::Answer>> {
        let sizes: Vec<usize> = entries.iter().map(Vec::len).collect();
        let none = |why: ProposeError| -> Vec<Vec<batch::Answer>> {
            let all = |many: usize| vec![Err(why.clone()); many];
            sizes.iter().copied().map(all).collect()
        };
        let Ok(_turn) = tokio::time::timeout(PROPOSE_WAIT, self.turn.lock()).await else {
            return none(ProposeError::NotProposed(format!(
                "the entries before this one did not commit within {} s",
                PROPOSE_WAIT.as_secs()
            )));
        };
        let tried = match self.try_first(entries).await {
            Ok(tried) => tried,
            Err(why) => return none(why),
        };
        let more_than_one = tried.iter().any(|entry| entry.passed.len() > 1);
        let form = if more_than_one && self.speaks(BATCH_PROTOCOL).await {
            Form::Together
        } else {
            Form::EachAlone
        };
        // `join_all` begins them in their order, and each is on its way to the log before it waits: they stand in the log as
        // they were tried
        let logged = tried.into_iter().map(|entry| async move {
            let said = self.log_passed(entry.passed, form).await;
            entry.fates.answers(said)
        });
        futures::future::join_all(logged).await
    }

    /// Logs the requests of one entry that passed their trial. One answer for each.
    async fn log_passed(&self, passed: Vec<RaftRequest>, form: Form) -> Vec<batch::Answer> {
        match (passed.len(), form) {
            // all were refused: there is no entry
            (0, Form::Together | Form::EachAlone) => Vec::new(),
            (1, Form::Together | Form::EachAlone) | (_, Form::EachAlone) => {
                futures::future::join_all(passed.into_iter().map(|one| self.log_entry(one))).await
            }
            (many, Form::Together) => {
                let entry = RaftRequest::Batch { requests: passed };
                batch::deal(many, self.log_entry(entry).await)
            }
        }
    }

    /// The trial of `entries` on this server's copy, once that has all entries of the log ([`trial::try_entries`]).
    async fn try_first(
        &self,
        entries: Vec<Vec<RaftRequest>>,
    ) -> Result<Vec<trial::Tried>, ProposeError> {
        let log_end = self.caught_up().await?;
        let (db, leader) = (self.sm.db.clone(), self.id);
        let tried = tokio::task::spawn_blocking(move || {
            let db = db.lock().unwrap_or_else(|p| p.into_inner());
            trial::try_entries(&db, leader, log_end, entries)
        })
        .await;
        match tried {
            Ok(Ok(tried)) => Ok(tried),
            Ok(Err(why)) => Err(ProposeError::NotProposed(format!(
                "the leader could not try the entry on its own copy ({why}), so it was not logged"
            ))),
            Err(why) => Err(ProposeError::NotProposed(format!(
                "the trial of the entry ended early ({why}), so it was not logged"
            ))),
        }
    }

    /// Waits until this server, which has to lead, has applied its whole log. The number of the last entry.
    async fn caught_up(&self) -> Result<u64, ProposeError> {
        let Some(raft) = self.handle() else {
            return Err(ProposeError::NotProposed(NO_CORE.into()));
        };
        let settled = |m: &Metrics| {
            m.running_state.is_err()
                || m.current_leader != Some(self.id)
                || m.last_applied.map(|l| l.index) == m.last_log_index
        };
        let m = raft
            .wait(Some(COPY_WAIT))
            .metrics(settled, "the leader applies its log")
            .await
            .map_err(|_| {
                ProposeError::NotProposed(format!(
                    "the leader did not apply its whole log within {} s (no majority answers it, or it has just begun to lead)",
                    COPY_WAIT.as_secs()
                ))
            })?;
        if m.running_state.is_err() {
            return Err(ProposeError::NotProposed(NO_CORE.into()));
        }
        if m.current_leader != Some(self.id) {
            return Err(ProposeError::NotLeader(m.current_leader));
        }
        Ok(m.last_log_index.unwrap_or(0))
    }

    /// Logs one entry and waits until it is applied, for at most [`PROPOSE_WAIT`].
    async fn log_entry(&self, entry: RaftRequest) -> batch::Answer {
        let Some(raft) = self.handle() else {
            return Err(ProposeError::NotProposed(NO_CORE.into()));
        };
        let written = tokio::time::timeout(PROPOSE_WAIT, raft.client_write(entry))
            .await
            .ok();
        write_outcome(written.map(|w| w.map(|r| r.data)))
    }

    /// How many writes this server put together since it started, and how long they waited for each other.
    pub fn queue_stats(&self) -> BatchStats {
        self.queue.stats()
    }

    /// OD20, M48: an entry that needs a newer Raft protocol than the base one is logged only
    /// once every node of the group (voters and learners: each one applies it) says it speaks
    /// it. What each member said is kept ([`Words`]) and read here, never asked per write: the
    /// first call of a process shares one round of questions, every later one pings nothing.
    /// Until then the write is refused for now (503 SlowDown); it never reaches a log a member
    /// could not read. Entries of the base protocol (every one today) pass without asking.
    async fn gate(&self, req: &RaftRequest) -> Result<(), String> {
        self.gate_for(req.protocol()).await
    }

    /// Whether every node of the group speaks protocol `need` ([`Self::gate`]): a leader picks
    /// the entries it logs by it (RF4: a request id, paged purges, from protocol 6 on).
    pub async fn speaks(&self, need: u32) -> bool {
        self.gate_for(need).await.is_ok()
    }

    /// The group's membership as this node's core holds it, each member with its address; or why
    /// there is none to act on ([`Membership`]).
    pub(crate) fn membership(&self) -> Membership {
        let Some(raft) = self.handle() else {
            return Membership::Unread(Unread::NoCore);
        };
        // the watch's guard is let go at the end of the statement
        let config = raft.metrics().borrow().membership_config.clone();
        Membership::of(
            self.id,
            config
                .nodes()
                .map(|(id, n)| (*id, n.addr.clone()))
                .collect(),
        )
    }

    /// The voters of the group as this node's core holds them now. `earlier` is what the data disks said when this node started
    /// ([`earlier_group`]): it tells a new node from one that lost its log.
    pub fn voters(&self, earlier: &Earlier) -> Voters {
        let Some(raft) = self.handle() else {
            return Voters::NoCore;
        };
        // the watch's guard is let go at the end of the statement
        let config = raft.metrics().borrow().membership_config.clone();
        let sets = config.membership().get_joint_config().clone();
        if !sets.iter().all(BTreeSet::is_empty) {
            return Voters::Are(sets);
        }
        match earlier {
            Earlier::Never => Voters::Newcomer,
            Earlier::Was(_) | Earlier::Unknown(_) => Voters::NotSaid,
        }
    }

    /// Whether this node's core knows who votes, whatever its disks said at the start.
    pub fn knows_voters(&self) -> bool {
        match self.voters(&Earlier::Never) {
            Voters::Are(_) => true,
            Voters::Newcomer | Voters::NotSaid | Voters::NoCore => false,
        }
    }

    /// Whether a core runs here: a node whose start failed has none until it starts again.
    pub fn has_core(&self) -> bool {
        self.handle().is_some()
    }

    /// Init's word on the upgrade: whether this node's release is pending its promotion
    /// ([`azlin_proto::admin_doc::UpgradeStatus`]). While it is, the node tells its group - in its ping
    /// and in the gate's reading of itself - that it speaks only the base protocol: a leader then logs
    /// no entry of a newer format (the `Proposed` wrapper, the paged and the missing-piece entries) for
    /// as long as any member can still be rolled back to a release that cannot decode it. The old
    /// release's `get_log_state` decodes the last entry of its own log at every start and exits 1 on
    /// one it does not know, and init's reboot into it (a crash loop, hung starts, the deadline) then
    /// leaves a node that cannot start on its own data (X-DELTA-NODE2-4). Entries of the base protocol
    /// are never held.
    pub fn set_upgrade_pending(&self, pending: bool) {
        if self.upgrade_pending.swap(pending, Ordering::Relaxed) != pending {
            if pending {
                log::info!(
                    target: "azlin::raft",
                    "this release is pending its promotion, or init's status is not read yet: the node tells its group it speaks only the base Raft protocol"
                );
            } else {
                log::info!(
                    target: "azlin::raft",
                    "init's status says this release is not pending a promotion: the node tells its group the Raft protocol it is built with"
                );
            }
        }
    }

    /// The Raft protocol this node tells its group it speaks: the one it is built with
    /// ([`azlin_proto::raft::PROTOCOL`]), or the base protocol while its release is pending its
    /// promotion ([`RaftNode::set_upgrade_pending`]).
    fn protocol(&self) -> u32 {
        if self.upgrade_pending.load(Ordering::Relaxed) {
            azlin_proto::raft::PROTOCOL_BASE
        } else {
            azlin_proto::raft::PROTOCOL
        }
    }

    /// What this node answers to `/rpc/ping` (REVIEW28-delta X-DELTA-NODE-DATA-10): its Raft as
    /// the metrics have it, and whether a core runs at all, so that a peer does not read the empty
    /// state of a missing core as a node that never had a log ([`PeerRaft::of`]). `ready` and
    /// `draining` are the node's own (the upgrade gate reads them).
    pub fn ping(
        &self,
        node_id: u64,
        release: String,
        ready: bool,
        draining: bool,
    ) -> azlin_proto::rpc::Ping {
        let (m, core) = self.metrics_and_core();
        azlin_proto::rpc::Ping {
            node_id,
            release,
            leader: m.current_leader,
            term: m.current_term,
            applied: m.last_applied.map(|l| l.index).unwrap_or(0),
            ready,
            draining,
            protocol: self.protocol(),
            core,
        }
    }

    /// One round of questions: every other member is asked at once (3 s at most), a member that
    /// answers has its word kept, one that does not keeps the word it had, the words of ids that
    /// left are dropped. The caller holds the round's lock. Whether a membership was read: on one
    /// that was not (no core runs, it has not reported yet) nobody is asked and no kept word is
    /// dropped or written over (X-DELTA-NODE-DATA-3).
    async fn ask_round(&self) -> bool {
        let Membership::Read(members) = self.membership() else {
            return false;
        };
        let others: Vec<(u64, String)> = members
            .iter()
            .filter(|(id, _)| **id != self.id)
            .map(|(id, addr)| (*id, addr.clone()))
            .collect();
        // the questions are made under the lock and asked after it is let go
        let questions: Vec<BoxFuture<'static, Option<u32>>> = {
            let ask = self.asker.read().unwrap_or_else(|p| p.into_inner());
            others.iter().map(|(id, _)| (*ask)(*id)).collect()
        };
        let answers = futures::future::join_all(questions).await;
        let mut changed = false;
        for ((id, addr), said) in others.iter().zip(answers) {
            changed |= self.words.learn(*id, addr, said);
        }
        changed |= self.words.retain(&members);
        if changed {
            self.words.persist().await;
        }
        if !others.is_empty() {
            self.words.asked.store(true, Ordering::SeqCst);
        }
        self.words.round_ended();
        true
    }

    /// A round of questions now, one at a time ([`Words::round`]). Whether a membership was read
    /// ([`Self::ask_round`]).
    async fn ask_members(&self) -> bool {
        let _one = self.words.round.lock().await;
        self.ask_round().await
    }

    /// The first question of a process: callers that find no round asked wait for the one that
    /// runs, and share its answers.
    async fn ensure_asked(&self) {
        if self.words.asked.load(Ordering::SeqCst) {
            return;
        }
        let _one = self.words.round.lock().await;
        if self.words.asked.load(Ordering::SeqCst) {
            return;
        }
        self.ask_round().await;
    }

    async fn gate_for(&self, need: u32) -> Result<(), String> {
        if need <= azlin_proto::raft::PROTOCOL_BASE {
            return Ok(());
        }
        self.ensure_asked().await;
        let members = match self.membership() {
            Membership::Read(members) => members,
            // a membership that was not read is not a group of nobody, for which every entry
            // would pass: nothing can be said to speak it (X-DELTA-NODE-DATA-3)
            Membership::Unread(why) => {
                return Err(format!(
                    "this entry needs Raft protocol {need} and this node has not read its group's membership ({}): it is refused until it has",
                    why.why()
                ));
            }
        };
        let verdict = azlin_proto::raft::protocol_gate(need, members.keys().copied(), |id| {
            if id == self.id {
                return Some(self.protocol());
            }
            members.get(&id).and_then(|addr| self.words.word(id, addr))
        });
        if verdict.is_err() {
            self.say_unheard(need, &members);
        }
        // this node's own word is the base one while its release is pending: say that, not only
        // "upgrade them all first", which blames a rollout that may be finished
        verdict.map_err(|why| {
            if self.upgrade_pending.load(Ordering::Relaxed) {
                format!("{why}; this node's release is not promoted yet, and until it is the node tells its group it speaks only the base protocol")
            } else {
                why
            }
        })
    }

    /// Asks the loop for a round now (a member nobody has heard may be one just added), without
    /// this write waiting for it, and says, at most once a minute, which members nobody has
    /// heard: their entries wait, and the refusal text blames an upgrade that may not be missing.
    fn say_unheard(&self, need: u32, members: &BTreeMap<u64, String>) {
        let unheard: Vec<u64> = members
            .iter()
            .filter(|(id, addr)| **id != self.id && self.words.word(**id, addr).is_none())
            .map(|(id, _)| *id)
            .collect();
        if unheard.is_empty() {
            return;
        }
        self.words.kick.notify_one();
        let t = crate::util::now();
        let last = self.words.told_at.load(Ordering::Relaxed);
        if t.saturating_sub(last) < 60
            || self
                .words
                .told_at
                .compare_exchange(last, t, Ordering::Relaxed, Ordering::Relaxed)
                .is_err()
        {
            return;
        }
        log::warn!(
            target: "azlin::raft",
            "node(s) {unheard:?} have not answered a ping since this process started and no earlier answer is kept: entries of protocol {need} wait"
        );
    }

    /// A read-index check at the leader (openraft's `ensure_linearizable`). A read after it sees
    /// every write committed before it.
    pub async fn ensure_linearizable(&self) -> Result<(), ProposeError> {
        let Some(raft) = self.handle() else {
            return Err(ProposeError::NotLeader(None));
        };
        if self.silent.load(Ordering::Acquire) {
            // the reader asks again in a moment, and by then another server leads
            return Err(ProposeError::NotLeader(None));
        }
        match raft.ensure_linearizable().await {
            Ok(_) => Ok(()),
            Err(RaftError::APIError(CheckIsLeaderError::ForwardToLeader(f))) => {
                Err(ProposeError::NotLeader(f.leader_id))
            }
            Err(RaftError::APIError(CheckIsLeaderError::QuorumNotEnough(_))) => {
                Err(ProposeError::NotLeader(None))
            }
            // a stopped core (it starts again by itself): no leader here for now
            Err(RaftError::Fatal(_)) => Err(ProposeError::NotLeader(None)),
        }
    }

    /// Makes the group what the map says: every server of it is a member, and the ones it names vote. A server that is to
    /// come in has to be there: it answers, and its release reads the log. One that is to vote also holds the log up to an
    /// entry that is written now. Whoever is missing holds up nobody else, and the group stays as it is for that one.
    ///
    /// One server leads alone and the map names two more that are still being installed. Were they made voters at once, every write
    /// would wait for one of them, for as long as the installation takes.
    ///
    /// # Errors
    /// What is not done yet, and why. The caller asks again later: a server that holds a part of the log goes on from there.
    pub async fn change_membership(&self, group: &Group) -> Result<(), VotersStay> {
        self.change_group(group, NEW_VOTER_WAIT).await
    }

    /// [`Self::change_membership`], waiting `wait` for the new voters.
    async fn change_group(&self, group: &Group, wait: Duration) -> Result<(), VotersStay> {
        // first the ones without a vote: they do not wait until a server that is to vote is installed
        let settled = self.settle_members(group).await;
        if self.votes_as(group) {
            return settled;
        }
        let (_, members) = self.config_now()?;
        let voters = group.voters().iter().copied();
        let outside: Vec<u64> = voters.filter(|id| !members.contains_key(id)).collect();
        if !outside.is_empty() {
            // `settled` says why they did not come in: they are silent or too old
            return settled.and(Err(VotersStay::Behind(outside)));
        }
        self.change_voters(group.voting(), wait).await?;
        // a voter that the map does not list any more is a member until here
        self.settle_members(group).await
    }

    /// Who votes now (while the voters are being changed: the old and the new ones), and every member.
    fn config_now(&self) -> Result<(BTreeSet<u64>, BTreeMap<u64, BasicNode>), VotersStay> {
        let raft = self.handle().ok_or(VotersStay::NoCore)?;
        // the watch's guard is let go at the end of the statement
        let config = raft.metrics().borrow().membership_config.clone();
        let nodes = config.nodes().map(|(id, node)| (*id, node.clone()));
        Ok((config.voter_ids().collect(), nodes.collect()))
    }

    /// Makes the members what `group` says, without a change to who votes. A server that votes now stays a member until its
    /// vote is taken from it.
    async fn settle_members(&self, group: &Group) -> Result<(), VotersStay> {
        let raft = self.handle().ok_or(VotersStay::NoCore)?;
        let (vote_now, nodes_now) = self.config_now()?;
        let word = |id: &u64, node: &BasicNode| self.words.word(*id, &node.addr);
        let mut followers: BTreeMap<u64, group::Follower> = BTreeMap::new();
        let mut ask: BTreeMap<u64, BasicNode> = BTreeMap::new();
        for (id, node) in group.servers() {
            if vote_now.contains(id) {
                continue;
            }
            // at another address it may be another machine, which took the place
            let word = word(id, node).filter(|_| nodes_now.get(id) == Some(node));
            match group::Follower::stays(word) {
                group::Follower::In => {
                    followers.insert(*id, group::Follower::In);
                }
                group::Follower::Silent | group::Follower::TooOld => {
                    ask.insert(*id, node.clone());
                }
            }
        }
        let others = nodes_now
            .iter()
            .filter(|(id, _)| vote_now.contains(id) && **id != self.id);
        let others: BTreeMap<u64, BasicNode> =
            others.map(|(id, node)| (*id, node.clone())).collect();
        let mut all = ask.clone();
        if ask.iter().any(|(id, node)| nodes_now.get(id) != Some(node)) {
            // somebody is to come in: what the voters read now decides what it has to read
            all.extend(others.clone());
        }
        let said = self.ask(&all).await;
        let needed = group::needed(
            azlin_proto::raft::PROTOCOL,
            others.keys().map(|id| said.get(id).copied()),
        );
        for (id, node) in &ask {
            let said = said.get(id).copied();
            followers.insert(
                *id,
                if nodes_now.get(id) == Some(node) {
                    group::Follower::stays(said)
                } else {
                    group::Follower::new(said, needed)
                },
            );
        }
        let which = |what: group::Follower| -> Vec<u64> {
            let these = followers.iter().filter(|(_, is)| **is == what);
            these.map(|(id, _)| *id).collect()
        };
        let voters = nodes_now.iter().filter(|(id, _)| vote_now.contains(id));
        let voters = voters.map(|(id, now)| (*id, group.servers().get(id).unwrap_or(now).clone()));
        let coming = which(group::Follower::In);
        let coming = coming
            .iter()
            .filter_map(|id| Some((*id, group.servers().get(id)?.clone())));
        let wanted: BTreeMap<u64, BasicNode> = voters.chain(coming).collect();
        if wanted != nodes_now {
            raft.change_membership(ChangeMembers::ReplaceAllNodes(wanted), false)
                .await?;
            // again: a round of questions in between drops the word of a server that is not a member yet
            self.keep_words(&ask, &said).await;
        }
        let old = which(group::Follower::TooOld);
        if !old.is_empty() {
            return Err(VotersStay::TooOld(old));
        }
        let silent = which(group::Follower::Silent);
        if !silent.is_empty() {
            return Err(VotersStay::NoAnswer(silent));
        }
        Ok(())
    }

    /// Makes `members` the voters. The ones that voted until now stay members.
    async fn change_voters(
        &self,
        members: BTreeMap<u64, BasicNode>,
        wait: Duration,
    ) -> Result<(), VotersStay> {
        let raft = self.handle().ok_or(VotersStay::NoCore)?;
        let (vote_now, _) = self.config_now()?;
        let ids: BTreeSet<u64> = members.keys().copied().collect();
        let new: Vec<u64> = ids.difference(&vote_now).copied().collect();
        if !new.is_empty() {
            self.ask_new(&new, &members).await?;
            // An entry each time, also when they are members already: a server that held the whole log and is gone since does not get
            // this one.
            let added = raft
                .change_membership(ChangeMembers::AddNodes(members), false)
                .await?;
            let index = added.log_id.index;
            // openraft's own wait (`add_learner`, blocking) is content with a server that is `replication_lag_threshold` entries
            // behind: on a young cluster that is one that holds nothing at all.
            let waited = raft
                .wait(Some(wait))
                .metrics(
                    |m| !matches!(all_hold(m, &new, index), Err(VotersStay::Behind(_))),
                    "the new voters hold the log",
                )
                .await;
            match waited {
                Ok(m) => all_hold(&m, &new, index)?,
                Err(WaitError::Timeout(..)) => all_hold(&raft.metrics().borrow(), &new, index)?,
                Err(WaitError::ShuttingDown) => return Err(VotersStay::NoCore),
            }
        }
        raft.change_membership(ChangeMembers::ReplaceAllVoters(ids), true)
            .await?;
        Ok(())
    }

    /// Asks each of `servers` which protocol it speaks, all at once, and keeps what they say. One that gives no answer is
    /// not in the result.
    async fn ask(&self, servers: &BTreeMap<u64, BasicNode>) -> BTreeMap<u64, u32> {
        // the questions are made under the lock and asked after it is let go
        let questions: Vec<BoxFuture<'static, Option<u32>>> = {
            let ask = self.asker.read().unwrap_or_else(|p| p.into_inner());
            servers.keys().map(|id| (*ask)(*id)).collect()
        };
        let answers = futures::future::join_all(questions).await;
        let said = servers.keys().zip(answers);
        let said = said.filter_map(|(id, said)| Some((*id, said?))).collect();
        self.keep_words(servers, &said).await;
        said
    }

    async fn keep_words(&self, servers: &BTreeMap<u64, BasicNode>, said: &BTreeMap<u64, u32>) {
        let mut changed = false;
        for (id, protocol) in said {
            if let Some(node) = servers.get(id) {
                changed |= self.words.learn(*id, &node.addr, Some(*protocol));
            }
        }
        if changed {
            self.words.persist().await;
        }
    }

    /// Asks the servers that are to vote whether they are there now. They are members already, and one of them may have gone away
    /// since: then nobody waits a minute for it to hold the log.
    async fn ask_new(
        &self,
        new: &[u64],
        members: &BTreeMap<u64, BasicNode>,
    ) -> Result<(), VotersStay> {
        let asked = members.iter().filter(|(id, _)| new.contains(id));
        let asked = asked.map(|(id, node)| (*id, node.clone())).collect();
        let said = self.ask(&asked).await;
        let silent: Vec<u64> = new
            .iter()
            .copied()
            .filter(|id| !said.contains_key(id))
            .collect();
        if silent.is_empty() {
            Ok(())
        } else {
            Err(VotersStay::NoAnswer(silent))
        }
    }

    /// Whether the voters are those of `group`, and no change of them is half done.
    fn votes_as(&self, group: &Group) -> bool {
        match self.voters(&Earlier::Never) {
            Voters::Are(sets) => sets == [group.voters().clone()],
            Voters::Newcomer | Voters::NotSaid | Voters::NoCore => false,
        }
    }

    /// Whether nothing is left to do for `group`: every server of it is a member, and nobody else; the voters are the ones it
    /// names, and no change of them is half done; and this server knows what each member without a vote reads. A new
    /// leader may not have heard one of those yet.
    pub fn is_made_of(&self, group: &Group) -> bool {
        let Ok((_, nodes)) = self.config_now() else {
            return false;
        };
        let mut followers = nodes.iter().filter(|(id, _)| !group.voters().contains(id));
        self.votes_as(group)
            && nodes == *group.servers()
            && followers.all(|(id, node)| self.words.word(*id, &node.addr).is_some())
    }

    /// What a leader sends (`/raft/append`): new entries, or only that it is there. Either way it says up to which entry
    /// everything counts, and this server keeps that ([`Self::own_copy`]).
    ///
    /// A new leader does not know that until an entry of its own term counts. Example: all servers lose power. Entry 950
    /// was saved, and the disks of all of them say "900 counts" when they start again. Until then the new leader says 900,
    /// and that is not kept.
    ///
    /// The answer also says what the clock of this server shows ([`clock::ClockWord`]).
    ///
    /// # Errors
    ///
    /// [`NotAppended::Ahead`]: the time in one of the entries has not come yet, by the clock of this server. It looks before it writes them
    /// into its log. When it looked later, while it applies them, two servers could come to two different states.
    pub async fn append(
        &self,
        req: AppendEntriesRequest<TypeConfig>,
    ) -> Result<network::Appended, NotAppended> {
        let Some(raft) = self.handle() else {
            let stopped: RaftError<u64> = RaftError::Fatal(openraft::error::Fatal::Stopped);
            return Err(stopped.into());
        };
        let sent = Sent::of(&req);
        self.times_have_come(&req, &sent).await?;
        let term = req.vote.leader_id().term;
        let committed = req.leader_commit.filter(|at| at.leader_id.term == term);
        let answer = raft.append_entries(req).await?;
        {
            let mut taken = self.taken.lock().unwrap_or_else(|p| p.into_inner());
            *taken = taken.after(&sent, &answer);
        }
        match answer {
            AppendEntriesResponse::Success
            | AppendEntriesResponse::PartialSuccess(_)
            | AppendEntriesResponse::Conflict => {
                if let Some(committed) = committed {
                    let mut heard = self.heard.lock().unwrap_or_else(|p| p.into_inner());
                    heard.word(committed.index, tokio::time::Instant::now());
                }
            }
            // a leader of an earlier term: what it says does not count any more
            AppendEntriesResponse::HigherVote(_) => {}
        }
        Ok(network::Appended {
            raft: answer,
            clock: self.time.word(),
        })
    }

    /// Whether the times in the entries of `req` have come, or bring the log no further than it is. The entries that count already are not
    /// asked: most voters have them.
    ///
    /// Example of the second: for a night no time server could be reached, and the clocks of two of three servers were an hour ahead. So the
    /// log is an hour ahead when they are set right, and for that hour each entry gets the time of the one before it. Files are saved in
    /// that hour too, so these entries are taken.
    async fn times_have_come(
        &self,
        req: &AppendEntriesRequest<TypeConfig>,
        sent: &Sent,
    ) -> Result<(), NotAppended> {
        let counts = |index: u64| req.leader_commit.is_some_and(|at| index <= at.index);
        let taken = *self.taken.lock().unwrap_or_else(|p| p.into_inner());
        let (mut ahead, mut reached) = (None, taken.before(sent));
        for (entry, time) in sent.entries() {
            if counts(entry.index) {
                reached = reached.max(*time);
                continue;
            }
            match (self.time.is_ahead(*time), ahead) {
                (Ahead::No, _) => {}
                (Ahead::By(_), Some((_, latest, _))) if latest >= *time => {}
                (Ahead::By(by), Some(_) | None) => ahead = Some((entry.index, *time, by)),
            }
        }
        let Some((index, time, by)) = ahead else {
            return Ok(());
        };
        if time <= reached {
            return Ok(());
        }
        // what was written before this program started is known only as far as it was applied
        let log = self.sm.read(|db| db.leader_time()).await;
        let log = log.map_err(|why| NotAppended::LogNotRead(why.to_string()))?;
        if time <= LeaderTime::from_secs(u64::try_from(log).unwrap_or(0)) {
            return Ok(());
        }
        let why = NotAppended::Ahead {
            index,
            leader: req.vote.leader_id().voted_for().unwrap_or_default(),
            secs: by.whole_secs().get(),
        };
        // the leader sends it again and again
        if self.refused_entry.swap(index, Ordering::Relaxed) != index {
            log::error!(target: "azlin::time", "{why}");
        }
        Err(why)
    }

    /// How far this server's copy of the metadata is.
    pub fn own_copy(&self) -> OwnCopy {
        // longer than a server that votes waits before it stands for election, so a change of the leader alone does not
        // make a copy unknown
        let for_long = Duration::from_millis(self.config.election_timeout_max.saturating_mul(4));
        let now = tokio::time::Instant::now();
        let m = self.metrics();
        let heard = self.heard.lock().unwrap_or_else(|p| p.into_inner());
        group::own_copy(&m, &heard, now, for_long)
    }

    /// A candidate's vote request (`/raft/vote`). A node that started without a vote in its log
    /// (a new one, or one that lost both log copies) grants none for two election timeouts unless
    /// it has heard from a leader: before the loss it may have voted for another candidate in
    /// the same term, and two votes of one voter in one term can make two leaders (R37). Then
    /// openraft decides (its error boxed: it is large).
    pub async fn vote(
        &self,
        req: openraft::raft::VoteRequest<u64>,
    ) -> Result<openraft::raft::VoteResponse<u64>, Box<RaftError<u64>>> {
        if let Some(until) = self.no_votes_until {
            let m = self.metrics();
            if tokio::time::Instant::now() < until && m.current_leader.is_none() {
                return Ok(openraft::raft::VoteResponse {
                    vote: m.vote,
                    vote_granted: false,
                    last_log_id: None,
                });
            }
        }
        let Some(raft) = self.handle() else {
            return Err(Box::new(RaftError::Fatal(openraft::error::Fatal::Stopped)));
        };
        raft.vote(req).await.map_err(Box::new)
    }

    /// Forces a snapshot now (`/admin/snapshot`; the chaos "snapshot + log truncation" scenarios).
    pub async fn trigger_snapshot(&self) -> Result<(), String> {
        let Some(raft) = self.handle() else {
            return Err(NO_CORE.into());
        };
        raft.trigger().snapshot().await.map_err(|e| e.to_string())
    }

    /// Shuts the core down for good (the node stops): no new core starts after it.
    pub async fn shutdown(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        if let Some(raft) = self.handle() {
            let _ = raft.shutdown().await;
        }
    }
}

impl batch::Log for RaftNode {
    async fn append(&self, entries: Vec<Vec<RaftRequest>>) -> Vec<Vec<batch::Answer>> {
        self.log_tried(entries).await
    }
}

/// What came of a look at who should lead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HandedOver {
    /// This server goes on, or it did not lead.
    Not,
    /// Another server leads now.
    Done,
    /// This server stopped its heartbeats and no other one took the lead, so it goes on.
    NobodyCame,
}

/// While this lives, a leader says no word to the others, so that they elect another one.
///
/// It is more than the heartbeats. For each read that has to see the newest state the leader asks the others whether it still leads, and
/// that keeps the lead as well: nobody stands for election who has just heard the leader. So these reads wait too.
struct Silence<'a> {
    raft: &'a Raft<TypeConfig>,
    word: &'a AtomicBool,
}

impl<'a> Silence<'a> {
    fn begin(raft: &'a Raft<TypeConfig>, word: &'a AtomicBool) -> Silence<'a> {
        word.store(true, Ordering::Release);
        raft.runtime_config().heartbeat(false);
        Silence { raft, word }
    }
}

impl Drop for Silence<'_> {
    fn drop(&mut self) {
        self.raft.runtime_config().heartbeat(true);
        self.word.store(false, Ordering::Release);
    }
}

/// Looks every [`LOOK_EVERY`] at the clock of the leader. Ends with the server.
async fn watch_the_clock(node: std::sync::Weak<RaftNode>) {
    loop {
        let pause = match node.upgrade() {
            Some(node) => match node.look_who_should_lead().await {
                HandedOver::Not | HandedOver::Done => LOOK_EVERY,
                HandedOver::NobodyCame => LOOK_AGAIN,
            },
            None => return,
        };
        tokio::time::sleep(pause).await;
    }
}

/// How several requests of one entry get into the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    /// As one entry.
    Together,
    /// As an entry each, while a server of the group runs a release that cannot read the other form.
    EachAlone,
}

/// Asks the members which Raft protocol they speak, at once and every [`SPOKE_EVERY`], on every
/// node whether it leads or not (REVIEW28 B5-1): a follower that wins the election after the
/// leader's machine died already knows what the others said. A write that finds a member without
/// a word asks for the next round now (`kick`); two rounds are never closer than
/// [`MIN_ROUND_GAP`], and while the membership is unread (no core, or no report yet) the loop
/// looks again after [`UNREAD_RETRY`] and asks nobody (X-DELTA-NODE-DATA-3). Ends when the node
/// is dropped or shut down.
async fn protocol_loop(node: std::sync::Weak<RaftNode>, kick: Arc<tokio::sync::Notify>) {
    use futures::FutureExt;
    loop {
        // the node is held only while it is looked at, never across the pause
        let (pause, kickable) = {
            let Some(n) = node.upgrade() else {
                return;
            };
            if n.stopping.load(Ordering::SeqCst) {
                return;
            }
            match n.words.hold() {
                Some(left) => (left, false),
                None => {
                    if n.ask_members().await {
                        // a request made before or during the round is answered by it (whether
                        // one was stored is of no interest, nothing failed)
                        let _ = kick.notified().now_or_never();
                        (SPOKE_EVERY, true)
                    } else {
                        (UNREAD_RETRY, false)
                    }
                }
            }
        };
        if kickable {
            tokio::select! {
                () = tokio::time::sleep(pause) => {}
                () = kick.notified() => {}
            }
        } else {
            tokio::time::sleep(pause).await;
        }
    }
}

/// Watches the core: one that a storage failure stopped (an entry that did not apply, a log
/// write no disk took, a snapshot that could not be built) starts again after a pause, 2 s
/// doubling to 30 s while it keeps stopping. Nothing is lost or skipped: the new core goes on
/// from the log and from `applied`. A cause that passes (space freed on a full disk) so ends
/// without a restart of the node, and the node never crash-loops over it (which would roll its
/// release back); one that stays (the same entry fails on every replica) keeps the core
/// stopped, with an event at every try. Ends when the node shuts the core down (M57, R04).
async fn keep_running(node: std::sync::Weak<RaftNode>, first: Duration) {
    let mut pause = first;
    let mut told: Option<tokio::time::Instant> = None;
    loop {
        let Some(n) = node.upgrade() else {
            return;
        };
        // only the metrics: a handle held here would keep a dropped node's core alive
        let rx = n.handle().map(|h| h.metrics());
        drop(n);
        let started = tokio::time::Instant::now();
        let stopped: String = if let Some(mut rx) = rx {
            let stopped = loop {
                // the state is copied out first: the watch's guard never lives across an await
                let state = rx.borrow_and_update().running_state.clone();
                if let Err(e) = state {
                    break e;
                }
                if rx.changed().await.is_err() {
                    let last = rx.borrow().running_state.clone();
                    break last.err().unwrap_or(openraft::error::Fatal::Stopped);
                }
            };
            drop(rx);
            if matches!(stopped, openraft::error::Fatal::Stopped) {
                return;
            }
            stopped.to_string()
        } else {
            // no core runs: a start failed, the reason is kept
            match node.upgrade() {
                Some(n) => n.last_start_error().unwrap_or_else(|| NO_CORE.into()),
                None => return,
            }
        };
        let Some(n) = node.upgrade() else {
            return;
        };
        if n.stopping.load(Ordering::SeqCst) {
            return;
        }
        if started.elapsed() >= RESTART_CALM {
            pause = first;
            told = None;
        }
        let what = format!(
            "this node's Raft stopped: {stopped}; it starts again in {:.1} s from where its log and meta.db stand",
            pause.as_secs_f32()
        );
        if told.is_none_or(|t| t.elapsed() >= RESTART_TELL) {
            crate::event!(log::Level::Error, "meta_corrupt", "{what}");
            told = Some(tokio::time::Instant::now());
        } else {
            log::warn!(target: "azlin::raft", "{what}");
        }
        drop(n);
        tokio::time::sleep(pause).await;
        pause = (pause * 2).min(RESTART_MAX);
        let Some(n) = node.upgrade() else {
            return;
        };
        if n.stopping.load(Ordering::SeqCst) {
            return;
        }
        match n.restart().await {
            Ok(()) => log::warn!(
                target: "azlin::raft",
                "this node's Raft started again after it stopped ({stopped})"
            ),
            Err(e) => crate::event!(
                log::Level::Error,
                "meta_corrupt",
                "this node's Raft did not start again: {e}"
            ),
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// K6: a proposal handed to the log that got no answer, or whose core stopped meanwhile, may
    /// still apply: MaybeApplied, never "throttled" as a refusal before the log is (K2-1, K2-3,
    /// K2-4 grew from the two being one). Not the leader stays NotLeader.
    #[test]
    fn k6_a_write_without_an_answer_may_still_apply_and_is_no_refusal() {
        use azlin_proto::outcome::MayHaveApplied;
        use openraft::error::{Fatal, ForwardToLeader};
        let timed_out = write_outcome(None);
        assert!(
            matches!(&timed_out, Err(ProposeError::MaybeApplied(m)) if m.contains("may still apply")),
            "K6: a write without an answer reads as refused: {timed_out:?}"
        );
        let stopped = write_outcome(Some(Err(RaftError::Fatal(Fatal::Stopped))));
        assert!(
            matches!(stopped, Err(ProposeError::MaybeApplied(_))),
            "K6: a core that stopped under the write reads as not the leader: {stopped:?}"
        );
        let forward = write_outcome(Some(Err(RaftError::APIError(
            ClientWriteError::ForwardToLeader(ForwardToLeader {
                leader_id: Some(2),
                leader_node: None,
            }),
        ))));
        assert!(matches!(forward, Err(ProposeError::NotLeader(Some(2)))));
        assert!(matches!(
            write_outcome(Some(Ok(RaftResponse::Ok))),
            Ok(RaftResponse::Ok)
        ));
        assert!(ProposeError::MaybeApplied(String::new()).may_have_applied());
        assert!(!ProposeError::NotProposed(String::new()).may_have_applied());
        assert!(!ProposeError::NotLeader(None).may_have_applied());
    }

    fn pristine() -> Option<PeerRaft> {
        Some(PeerRaft {
            term: 0,
            applied: 0,
            has_leader: false,
        })
    }

    fn running(term: u64) -> Option<PeerRaft> {
        Some(PeerRaft {
            term,
            applied: 40,
            has_leader: true,
        })
    }

    pub(in crate::s3d) fn test_net() -> network::Factory {
        let control = crate::s3d::control::Control::new(
            1,
            None,
            None,
            azlin_proto::keys::BoxKey::generate(),
            Duration::from_secs(10),
            86_400,
        );
        network::Factory {
            client: Arc::new(crate::s3d::cluster::Client::new(Arc::new(control), None)),
            sends: network::SnapshotSends::new(Arc::new(
                crate::s3d::pg::budget::Budgets::unlimited(),
            )),
        }
    }

    pub(super) fn put(key: &str, meta_bytes: usize) -> RaftRequest {
        RaftRequest::Put {
            bucket: "b".into(),
            key: key.into(),
            meta: azlin_proto::raft::ObjectMeta {
                size: azlin_proto::units::ByteSize::new(1),
                etag: "e".into(),
                user_meta: vec![("x".into(), "y".repeat(meta_bytes))],
                ..Default::default()
            },
            if_match: None,
            if_none_match_any: false,
            quota: azlin_proto::raft::QuotaCheck::Enforce(azlin_proto::raft::StoredBytes(u64::MAX)),
        }
    }

    /// M57: meta.db's disk fills under a running node and is freed again. The node stayed broken
    /// ("database or disk is full") until it was restarted. Now the entry that met the full disk
    /// stops the core with nothing of it kept; once there is room the core starts again by
    /// itself, applies that entry (never skips it) and takes writes again.
    #[tokio::test]
    async fn a_full_meta_disk_freed_again_lets_the_node_go_on_without_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let log = LogStore::open(&dir.path().join("raft.db")).unwrap();
        let sm =
            StateMachine::open(&dir.path().join("meta.db"), &dir.path().join("snapshots")).unwrap();
        let node = RaftNode::start(1, RaftNode::config(true), test_net(), log, sm.clone())
            .await
            .unwrap();
        node.initialize(BTreeMap::from([(1, BasicNode::new("127.0.0.1:1"))]))
            .await
            .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        while !node.is_leader().await {
            assert!(tokio::time::Instant::now() < deadline, "no leader");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let r = node.propose_to_log(put("k1", 10)).await;
        assert!(matches!(r, Ok(RaftResponse::Written { .. })), "{r:?}");
        // the disk is full: meta.db gets no page more
        {
            let db = sm.lock();
            let pages: i64 = db
                .conn
                .query_row("pragma page_count", [], |r| r.get(0))
                .unwrap();
            db.conn
                .execute_batch(&format!("pragma max_page_count = {pages}"))
                .unwrap();
        }
        // the disk filled up after the trial of this entry
        let r = node.log_entry(put("k2", 256 << 10)).await;
        assert!(!matches!(r, Ok(RaftResponse::Written { .. })), "{r:?}");
        // space is freed
        sm.lock()
            .conn
            .execute_batch("pragma max_page_count = 1073741823")
            .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        loop {
            match node.propose_to_log(put("k3", 10)).await {
                Ok(RaftResponse::Written { .. }) => break,
                other => {
                    assert!(
                        tokio::time::Instant::now() < deadline,
                        "the node did not go on: {other:?}"
                    );
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        }
        {
            let db = sm.lock();
            assert!(
                db.object("b", "k2", false).unwrap().is_some(),
                "the entry the full disk held up applied: never skipped"
            );
            assert!(db.object("b", "k3", false).unwrap().is_some());
        }
        node.shutdown().await;
    }

    /// REVIEW28 B5-4: a start over a committed entry that a full disk cannot apply returned an
    /// error and the process exited (init counted five exits and rolled the release back). The
    /// node stays up without a core, answers as a stopped one, and the core starts by itself once
    /// there is room; the entry applies, never skipped. (RED not run: on the old code `start`
    /// returns `Err` and the unwrap fails.)
    #[tokio::test]
    async fn review28_b5_4_a_node_starts_over_a_committed_entry_the_full_disk_cannot_apply() {
        let dir = tempfile::tempdir().unwrap();
        let log = LogStore::open(&dir.path().join("raft.db")).unwrap();
        let sm =
            StateMachine::open(&dir.path().join("meta.db"), &dir.path().join("snapshots")).unwrap();
        let node = RaftNode::start(
            1,
            RaftNode::config(true),
            test_net(),
            log.clone(),
            sm.clone(),
        )
        .await
        .unwrap();
        node.initialize(BTreeMap::from([(1, BasicNode::new("127.0.0.1:1"))]))
            .await
            .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        while !node.is_leader().await {
            assert!(tokio::time::Instant::now() < deadline, "no leader");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let r = node.propose_to_log(put("k1", 10)).await;
        assert!(matches!(r, Ok(RaftResponse::Written { .. })), "{r:?}");
        let pages: i64 = {
            let db = sm.lock();
            let pages: i64 = db
                .conn
                .query_row("pragma page_count", [], |r| r.get(0))
                .unwrap();
            db.conn
                .execute_batch(&format!("pragma max_page_count = {pages}"))
                .unwrap();
            pages
        };
        // the disk filled up after the trial of this entry
        let r = node.log_entry(put("k2", 256 << 10)).await;
        assert!(!matches!(r, Ok(RaftResponse::Written { .. })), "{r:?}");
        node.shutdown().await;
        drop(node);
        // a fresh state machine over the same files (the first one's fence moved on), still full
        let sm2 =
            StateMachine::open(&dir.path().join("meta.db"), &dir.path().join("snapshots")).unwrap();
        sm2.lock()
            .conn
            .execute_batch(&format!("pragma max_page_count = {pages}"))
            .unwrap();
        let node = RaftNode::start(1, RaftNode::config(true), test_net(), log, sm2.clone())
            .await
            .expect("the node starts without a core instead of failing");
        assert_eq!(node.metrics().current_leader, None);
        let r = node.propose_to_log(put("k4", 10)).await;
        assert!(matches!(r, Err(ProposeError::NotProposed(_))), "{r:?}");
        assert!(node.last_start_error().is_some());
        // space is freed: the core starts by itself and applies k2
        sm2.lock()
            .conn
            .execute_batch("pragma max_page_count = 1073741823")
            .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        loop {
            match node.propose_to_log(put("k3", 10)).await {
                Ok(RaftResponse::Written { .. }) => break,
                other => {
                    assert!(
                        tokio::time::Instant::now() < deadline,
                        "the node did not go on: {other:?}"
                    );
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        }
        {
            let db = sm2.lock();
            assert!(
                db.object("b", "k2", false).unwrap().is_some(),
                "the entry the full disk held up applied: never skipped"
            );
        }
        assert!(node.last_start_error().is_none());
        node.shutdown().await;
    }

    /// Node 1 of a group of `members` on a log and a meta.db in `dir`; the other members have no
    /// pin, so the real ping fails and the tests script the answers. Returns once the node
    /// sees the members and has asked them once (the real ping, which fails): the loop's next
    /// round is then [`MIN_ROUND_GAP`] away at the soonest.
    pub(super) async fn group_of(dir: &std::path::Path, members: &[(u64, &str)]) -> Arc<RaftNode> {
        let log = LogStore::open(&dir.join("raft.db")).unwrap();
        let sm = StateMachine::open(&dir.join("meta.db"), &dir.join("snapshots")).unwrap();
        let node = RaftNode::start(1, RaftNode::config(true), test_net(), log, sm)
            .await
            .unwrap();
        node.initialize(
            members
                .iter()
                .map(|(id, addr)| (*id, BasicNode::new(*addr)))
                .collect(),
        )
        .await
        .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !matches!(node.membership(), Membership::Read(m) if m.len() >= members.len()) {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the node never saw its members"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // the first round of this process (the real ping, which fails)
        assert!(node.ask_members().await, "the membership was read");
        node
    }

    /// REVIEW28 B5-1: a new leader had no word of a member that was down, read it as the base
    /// protocol, and kept every protocol 6 and 7 entry off for as long as the member was down.
    /// What a member said is kept: a process that starts later, while the member is silent, still
    /// knows it.
    #[tokio::test]
    async fn review28_b5_1_a_new_process_knows_the_words_the_old_one_kept() {
        let dir = tempfile::tempdir().unwrap();
        let members = [(1, "127.0.0.1:1"), (2, "127.0.0.1:2")];
        let node = group_of(dir.path(), &members).await;
        node.set_asker(|id| (id == 2).then_some(azlin_proto::raft::PROTOCOL));
        node.ask_members().await;
        assert!(node.speaks(azlin_proto::raft::PROPOSED_PROTOCOL).await);
        node.shutdown().await;
        drop(node);
        // the next process over the same files: member 2 answers nothing now
        let again = group_of(dir.path(), &members).await;
        again.set_asker(|_| None);
        assert!(
            again.speaks(azlin_proto::raft::PROPOSED_PROTOCOL).await,
            "the word the old process kept"
        );
        assert!(again.speaks(azlin_proto::raft::KEEP_K_PROTOCOL).await);
        again.shutdown().await;
    }

    /// A word is learned on every node by the rounds of questions, not by the proposals of the
    /// leader: a follower that wins the election already knows, and a member that stops
    /// answering keeps the word it had.
    #[tokio::test]
    async fn review28_b5_1_a_follower_learns_every_members_word_before_it_leads() {
        let dir = tempfile::tempdir().unwrap();
        let node = group_of(dir.path(), &[(1, "127.0.0.1:1"), (2, "127.0.0.1:2")]).await;
        node.set_asker(|id| (id == 2).then_some(azlin_proto::raft::PROTOCOL));
        node.ask_members().await;
        node.set_asker(|_| None);
        node.ask_members().await;
        assert!(
            node.speaks(azlin_proto::raft::PROPOSED_PROTOCOL).await,
            "a failed ping erased the word"
        );
        // the member goes back to a release that reads less (an operator's rollback): its next
        // answer is its word
        node.set_asker(|_| Some(azlin_proto::raft::PROPOSED_PROTOCOL - 1));
        node.ask_members().await;
        assert!(!node.speaks(azlin_proto::raft::PROPOSED_PROTOCOL).await);
        node.shutdown().await;
    }

    /// A member nobody ever heard stays the base protocol, and the refusal says it was not heard.
    #[tokio::test]
    async fn review28_b5_1_a_member_nobody_heard_stays_the_base_protocol() {
        let dir = tempfile::tempdir().unwrap();
        let node = group_of(dir.path(), &[(1, "127.0.0.1:1"), (3, "127.0.0.1:3")]).await;
        node.set_asker(|_| None);
        node.ask_members().await;
        assert!(node.speaks(azlin_proto::raft::PROTOCOL_BASE).await);
        assert!(!node.speaks(azlin_proto::raft::PROTOCOL_BASE + 1).await);
        let why = node
            .gate_for(azlin_proto::raft::PROPOSED_PROTOCOL)
            .await
            .unwrap_err();
        assert!(
            why.contains("node 3 has not said which protocol it speaks"),
            "{why}"
        );
        node.shutdown().await;
    }

    /// A word belongs to the member that said it, at the address it said it from: one that left
    /// the group is dropped, and one that answers from another address (a replacement took the
    /// id) starts unknown again.
    #[tokio::test]
    async fn review28_b5_1_a_member_that_left_or_moved_loses_its_word() {
        let dir = tempfile::tempdir().unwrap();
        let log = LogStore::open(&dir.path().join("raft.db")).unwrap();
        let words = Words::load(&log);
        assert!(words.learn(2, "10.0.0.2:7000", Some(7)));
        assert!(!words.learn(2, "10.0.0.2:7000", Some(7)), "nothing new");
        assert!(
            !words.learn(2, "10.0.0.2:7000", None),
            "no answer changes nothing"
        );
        assert_eq!(words.word(2, "10.0.0.2:7000"), Some(7));
        assert_eq!(words.word(2, "10.0.0.9:7000"), None, "another address");
        assert_eq!(words.word(3, "10.0.0.3:7000"), None, "never heard");
        // it is kept in the log's store, and read again
        words.persist().await;
        let back = Words::load(&log);
        assert_eq!(back.word(2, "10.0.0.2:7000"), Some(7));
        // a member that left
        let members = BTreeMap::from([(1u64, "10.0.0.1:7000".to_string())]);
        assert!(words.retain(&members));
        assert_eq!(words.word(2, "10.0.0.2:7000"), None);
        assert!(!words.retain(&members), "nothing more to drop");
        // a damaged value starts empty (the safe side)
        log.set_kv(PROTOCOLS_KEY, b"{not json").unwrap();
        assert_eq!(Words::load(&log).word(2, "10.0.0.2:7000"), None);
    }

    /// REVIEW28 B1-5: every write asked each member whose entry had expired, so a member that is
    /// down cost a burst of writes a 3 s wait each, and the leader a connect per write. Twelve
    /// writes at once find no round asked: one round runs, they wait for it and share its
    /// answers; a hundred more ask nobody.
    #[tokio::test]
    async fn review28_b5_1_a_burst_of_writes_asks_a_silent_member_once() {
        let dir = tempfile::tempdir().unwrap();
        let node = group_of(dir.path(), &[(1, "127.0.0.1:1"), (2, "127.0.0.1:2")]).await;
        let calls = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let counted = calls.clone();
        *node.asker.write().unwrap() = Box::new(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
            Box::pin(async {
                tokio::time::sleep(Duration::from_millis(200)).await;
                None
            })
        });
        // pretend this process has not asked yet
        node.words.asked.store(false, Ordering::SeqCst);
        let started = tokio::time::Instant::now();
        let burst: Vec<_> = (0..12)
            .map(|_| {
                let n = node.clone();
                tokio::spawn(async move { n.speaks(azlin_proto::raft::PROPOSED_PROTOCOL).await })
            })
            .collect();
        for b in burst {
            assert!(!b.await.unwrap(), "member 2 never answered");
        }
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "twelve writes asked the silent member"
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the writes waited one after the other: {:?}",
            started.elapsed()
        );
        // after the first round no write asks anybody
        for _ in 0..100 {
            let _ = node.speaks(azlin_proto::raft::PROPOSED_PROTOCOL).await;
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        node.shutdown().await;
    }

    /// The core of `node`, taken out: the node is as `restart` leaves one whose core did not start
    /// (B5-4). Put it back with [`put_core`].
    fn take_core(node: &RaftNode) -> Option<Raft<TypeConfig>> {
        node.raft.write().unwrap().take()
    }

    fn put_core(node: &RaftNode, core: Option<Raft<TypeConfig>>) {
        *node.raft.write().unwrap() = core;
    }

    /// A node whose start has no core, reached the way B5-4 reaches it: a one-node group whose
    /// last committed entry a full meta disk cannot apply, so `Raft::new` fails at the next start
    /// and the node stays up without one. `between` runs on the log after the first node is gone
    /// and before the second starts. Returns the second node, its log and its state machine (the
    /// disk is still full: lift it with `pragma max_page_count = 1073741823`).
    async fn started_without_a_core(
        dir: &std::path::Path,
        between: impl FnOnce(&LogStore),
    ) -> (Arc<RaftNode>, LogStore, StateMachine) {
        let log = LogStore::open(&dir.join("raft.db")).unwrap();
        let sm = StateMachine::open(&dir.join("meta.db"), &dir.join("snapshots")).unwrap();
        let node = RaftNode::start(
            1,
            RaftNode::config(true),
            test_net(),
            log.clone(),
            sm.clone(),
        )
        .await
        .unwrap();
        node.initialize(BTreeMap::from([(1, BasicNode::new("127.0.0.1:1"))]))
            .await
            .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        while !node.is_leader().await {
            assert!(tokio::time::Instant::now() < deadline, "no leader");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let r = node.propose_to_log(put("k1", 10)).await;
        assert!(matches!(r, Ok(RaftResponse::Written { .. })), "{r:?}");
        let pages: i64 = {
            let db = sm.lock();
            let pages: i64 = db
                .conn
                .query_row("pragma page_count", [], |r| r.get(0))
                .unwrap();
            db.conn
                .execute_batch(&format!("pragma max_page_count = {pages}"))
                .unwrap();
            pages
        };
        // the disk filled up after the trial of this entry
        let r = node.log_entry(put("k2", 256 << 10)).await;
        assert!(!matches!(r, Ok(RaftResponse::Written { .. })), "{r:?}");
        node.shutdown().await;
        drop(node);
        between(&log);
        // a fresh state machine over the same files (the first one's fence moved on), still full
        let sm2 = StateMachine::open(&dir.join("meta.db"), &dir.join("snapshots")).unwrap();
        sm2.lock()
            .conn
            .execute_batch(&format!("pragma max_page_count = {pages}"))
            .unwrap();
        let node = RaftNode::start(
            1,
            RaftNode::config(true),
            test_net(),
            log.clone(),
            sm2.clone(),
        )
        .await
        .expect("the node starts without a core instead of failing");
        (node, log, sm2)
    }

    /// REVIEW28-delta X-DELTA-NODE-DATA-3: a node without a Raft core (B5-4: its start failed)
    /// held the empty membership of `Metrics::new_initial`, took every member for gone, dropped
    /// every word it had kept and wrote the empty set over them; the off-site restore then fell
    /// back to the commit without PutIfAbsent (ST-34: a key a client deleted can come back). A
    /// membership that was not read is not a group of nobody: nobody is asked, nothing kept is
    /// dropped. (RED not run: on the old code the round drops member 2's word and
    /// `Words::load` afterwards has none.)
    #[tokio::test]
    async fn review28_delta_node_data_3_a_node_without_a_core_keeps_the_words_it_kept() {
        let proto = azlin_proto::raft::PROTOCOL;
        let dir = tempfile::tempdir().unwrap();
        let node = group_of(dir.path(), &[(1, "127.0.0.1:1"), (2, "127.0.0.1:2")]).await;
        node.set_asker(move |id| (id == 2).then_some(proto));
        assert!(node.ask_members().await);
        assert_eq!(
            Words::load(&node.log).word(2, "127.0.0.1:2"),
            Some(proto),
            "kept before the core went"
        );
        let core = take_core(&node);
        assert_eq!(node.membership(), Membership::Unread(Unread::NoCore));
        assert!(
            !node.ask_members().await,
            "a round on no membership asks nobody"
        );
        assert_eq!(
            node.words.word(2, "127.0.0.1:2"),
            Some(proto),
            "the word in memory"
        );
        assert_eq!(
            Words::load(&node.log).word(2, "127.0.0.1:2"),
            Some(proto),
            "the word in the log's store: a node without a core wrote the empty set over it"
        );
        put_core(&node, core);
        assert!(
            node.speaks(azlin_proto::raft::PROPOSED_PROTOCOL).await,
            "the word was still there when the core came back"
        );
        node.shutdown().await;
    }

    /// X-DELTA-NODE-DATA-3, the gate's site: `protocol_gate` over no member passes (every one of
    /// zero speaks the protocol), so a node that had read no membership said it could log an entry
    /// of any protocol. It refuses, and says why.
    #[tokio::test]
    async fn review28_delta_node_data_3_the_gate_refuses_a_membership_it_has_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let node = group_of(dir.path(), &[(1, "127.0.0.1:1"), (2, "127.0.0.1:2")]).await;
        node.set_asker(|_| Some(azlin_proto::raft::PROTOCOL));
        assert!(node.ask_members().await);
        assert!(node.speaks(azlin_proto::raft::PROPOSED_PROTOCOL).await);
        let core = take_core(&node);
        assert!(
            !node.speaks(azlin_proto::raft::PROPOSED_PROTOCOL).await,
            "no core, no membership, no gate open"
        );
        let why = node
            .gate_for(azlin_proto::raft::KEEP_K_PROTOCOL)
            .await
            .unwrap_err();
        assert!(
            why.contains("has not read its group's membership") && why.contains("no Raft core"),
            "{why}"
        );
        assert!(
            node.gate_for(azlin_proto::raft::PROTOCOL_BASE)
                .await
                .is_ok(),
            "an entry of the base protocol needs no gate"
        );
        put_core(&node, core);
        node.shutdown().await;
    }

    /// X-DELTA-NODE-DATA-3, the classification: an empty membership (openraft's watch holds one
    /// until the core's first report, and a node with no log has none) and one that does not name
    /// this node are not a group to ask or to judge a gate over.
    #[test]
    fn review28_delta_node_data_3_an_empty_membership_is_not_a_group_of_nobody() {
        let none = BTreeMap::new();
        assert_eq!(
            Membership::of(1, none),
            Membership::Unread(Unread::Empty),
            "the metrics of a core that has not reported"
        );
        let others = BTreeMap::from([(2, "10.0.0.2:7000".to_string())]);
        assert_eq!(
            Membership::of(1, others),
            Membership::Unread(Unread::NotAMember)
        );
        let group = BTreeMap::from([
            (1, "10.0.0.1:7000".to_string()),
            (2, "10.0.0.2:7000".to_string()),
        ]);
        assert_eq!(
            Membership::of(1, group.clone()),
            Membership::Read(group),
            "a learner or a voter that names this node is read"
        );
        // what the old code did with the empty one: the gate over no member passes
        assert!(
            azlin_proto::raft::protocol_gate(azlin_proto::raft::PROPOSED_PROTOCOL, [], |_| None)
                .is_ok(),
            "why an unread membership must never reach the gate"
        );
    }

    /// X-DELTA-NODE-DATA-3, the start's site: a start that has no core (an entry a full disk
    /// cannot apply) runs the protocol loop at once, and its first round read the empty
    /// membership and wrote `{}` over the words in the log's store. The words survive it, and
    /// the gate refuses meanwhile. (RED not run: the old loop's first round drops them.)
    #[tokio::test]
    async fn review28_delta_node_data_3_a_start_without_a_core_leaves_the_words_in_the_store() {
        let proto = azlin_proto::raft::PROTOCOL;
        let dir = tempfile::tempdir().unwrap();
        let (node, log, sm) = started_without_a_core(dir.path(), |log| {
            // what an earlier process of this node kept of member 2
            let words = BTreeMap::from([(
                2u64,
                Word {
                    protocol: azlin_proto::raft::PROTOCOL,
                    addr: "127.0.0.1:2".into(),
                },
            )]);
            log.set_kv(PROTOCOLS_KEY, &serde_json::to_vec(&words).unwrap())
                .unwrap();
        })
        .await;
        assert!(!node.has_core());
        // the loop's first turn has run
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(
            Words::load(&log).word(2, "127.0.0.1:2"),
            Some(proto),
            "a start without a core wrote the empty set over the words"
        );
        assert!(!node.speaks(azlin_proto::raft::PROPOSED_PROTOCOL).await);
        node.shutdown().await;
        drop(sm);
    }

    /// X-DELTA-NODE-DATA-3, the other half of the fix: a write that finds a member nobody has
    /// heard (one just added) asks the loop for a round at once, and the round comes within
    /// [`MIN_ROUND_GAP`] and not at the next turn, [`SPOKE_EVERY`] away. The write does not wait
    /// for it. (RED: the old loop sleeps its whole turn. The test lets the loop settle into that
    /// turn first - its own round after the 1 s retry and the hold of the last one comes about
    /// 3 s in, and a window that opened before it passed with the kick deleted:
    /// X-DELTA-NODE-INIT-18.)
    #[tokio::test]
    async fn review28_delta_node_data_3_a_member_nobody_heard_is_asked_at_once() {
        let proto = azlin_proto::raft::PROTOCOL;
        let dir = tempfile::tempdir().unwrap();
        let node = group_of(dir.path(), &[(1, "127.0.0.1:1"), (2, "127.0.0.1:2")]).await;
        node.set_asker(|_| None);
        assert!(node.ask_members().await);
        // the loop's own round (after its retry, once MIN_ROUND_GAP has passed) has run, and it
        // sleeps its whole turn now: only the kick can bring the next round before SPOKE_EVERY
        tokio::time::sleep(MIN_ROUND_GAP + Duration::from_secs(1)).await;
        let started = tokio::time::Instant::now();
        assert!(
            !node.speaks(azlin_proto::raft::PROPOSED_PROTOCOL).await,
            "member 2 was never heard"
        );
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "the write waited for a round"
        );
        // it answers from now on
        node.set_asker(move |id| (id == 2).then_some(proto));
        // the kicked round waits out MIN_ROUND_GAP after the last one at the most; the loop's own
        // next turn is SPOKE_EVERY after it
        let deadline = tokio::time::Instant::now() + MIN_ROUND_GAP + Duration::from_secs(1);
        loop {
            if node.speaks(azlin_proto::raft::PROPOSED_PROTOCOL).await {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "no round came within {MIN_ROUND_GAP:?} of the kick (the loop's own turn is {SPOKE_EVERY:?} after the last)"
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        node.shutdown().await;
    }

    /// openraft 0.9's `Config::default()` runs clap's argument parser, which links clap, byte-unit
    /// and rust_decimal into the image for nothing. The config names every field instead, with
    /// openraft's documented defaults where the node has no opinion; a field a new openraft adds
    /// becomes a compile error here rather than a silent default.
    #[test]
    fn the_raft_config_names_every_field_and_never_runs_clap() {
        let src = include_str!("mod.rs");
        let body = &src[src.find("pub fn config(fast: bool)").unwrap()..];
        let body = &body[..body.find("\n    }\n").unwrap()];
        assert!(!body.contains("Default::default()"), "{body}");
        let c = RaftNode::config(false);
        assert_eq!(c.snapshot_max_chunk_size, 3 * 1024 * 1024);
        assert!(c.enable_tick && c.enable_heartbeat && c.enable_elect);
        #[allow(deprecated)]
        let send = c.send_snapshot_timeout;
        assert_eq!(send, 0);
        assert!(c.clone().validate().is_ok());
    }

    #[test]
    fn raft_messages_stay_small_enough_for_a_768_mb_node() {
        // At most 64 entries per append, each of at most 2048 chunk refs (8 GiB of object).
        let c = RaftNode::config(false);
        assert!(c.max_payload_entries <= 64);
        assert_eq!(MAX_CHUNKS_PER_ENTRY, 2048);
        let chunk = azlin_proto::raft::ChunkRef {
            id: [0; 16],
            len: 1,
            piece_len: 1,
            rot: 0,
            pieces: vec![],
            blake3: [0; 32],
            epoch: 0,
        };
        let put = |n: usize| RaftRequest::Put {
            bucket: "b".into(),
            key: "k".into(),
            meta: azlin_proto::raft::ObjectMeta {
                chunks: vec![chunk.clone(); n],
                ..Default::default()
            },
            if_match: None,
            if_none_match_any: false,
            quota: azlin_proto::raft::QuotaCheck::Enforce(azlin_proto::raft::StoredBytes(u64::MAX)),
        };
        assert_eq!(entry_chunks(&put(3)), 3);
        assert!(entry_fits(&put(MAX_CHUNKS_PER_ENTRY)));
        assert!(
            !entry_fits(&put(MAX_CHUNKS_PER_ENTRY + 1)),
            "a 5 TiB single PUT"
        );
        assert!(entry_fits(&RaftRequest::Noop));
    }

    #[test]
    fn a_fresh_node_forms_a_new_block_only_when_every_member_answers_pristine() {
        // a new 2+1 block: both peers answer and have no log yet
        assert_eq!(
            bootstrap_decision(3, true, &[pristine(), pristine()], false),
            Bootstrap::Initialize
        );
        // one peer still boots: the block waits for it (it might run the block already)
        assert_eq!(
            bootstrap_decision(3, true, &[pristine(), None], false),
            Bootstrap::Wait
        );
        // alone it waits: a single node of three never forms a block
        assert_eq!(
            bootstrap_decision(3, true, &[None, None], false),
            Bootstrap::Wait
        );
        // a one-node block (1+0) forms at once
        assert_eq!(
            bootstrap_decision(1, true, &[], false),
            Bootstrap::Initialize
        );
        // nor with two of four
        assert_eq!(
            bootstrap_decision(4, true, &[pristine(), None, None], false),
            Bootstrap::Wait
        );
    }

    /// A block that grows: its first server runs the group alone, the map makes two new servers
    /// voters, and the founder misses one ping (busy changing the membership) while the other
    /// newcomer answers without a log. Two of three answered, both pristine, and the newcomer
    /// formed a second group with the founder as a voter; its leader's appends then crashed the
    /// founder's Raft (chaos leader-loss-mid-commit, stage 1'). A member that did not answer may
    /// hold the block's history: nobody forms a block without hearing from every member.
    #[test]
    fn a_member_that_did_not_answer_may_hold_the_history_so_nobody_forms_a_block() {
        assert_eq!(
            bootstrap_decision(3, true, &[None, pristine()], false),
            Bootstrap::Wait
        );
        assert_eq!(
            bootstrap_decision(5, true, &[pristine(), pristine(), pristine(), None], false),
            Bootstrap::Wait
        );
        // every member answered without a log: a new block
        assert_eq!(
            bootstrap_decision(3, true, &[pristine(), pristine()], false),
            Bootstrap::Initialize
        );
    }

    /// R01: a stage-0 node boots without the disk that held its Raft log (it did not mount, it
    /// died, it was pulled). Its only member is "pristine", so it formed a new, empty group that
    /// took writes, and those vanished when the old log came back. The other disks say the node
    /// was in a group: it refuses instead, and only a node that never was forms one.
    #[test]
    fn a_node_whose_log_is_missing_never_forms_a_new_group() {
        assert_eq!(bootstrap_decision(1, true, &[], true), Bootstrap::Refuse);
        assert_eq!(
            bootstrap_decision(3, true, &[pristine(), pristine()], true),
            Bootstrap::Refuse
        );
        // joining a running group stays allowed: the leader sends the log
        assert_eq!(
            bootstrap_decision(3, true, &[running(4), pristine()], true),
            Bootstrap::Join
        );
        let dir = tempfile::tempdir().unwrap();
        let disks: Vec<std::path::PathBuf> = (0..3)
            .map(|i| dir.path().join(format!("azlin-data{i}")))
            .collect();
        for d in &disks {
            std::fs::create_dir_all(d).unwrap();
        }
        assert_eq!(earlier_group(&disks, 1), Earlier::Never, "a new node");
        mark_group(&disks, 1);
        // data0 (with the log) is gone: the others still say it
        let rest = disks.get(1..).unwrap().to_vec();
        assert!(earlier_group(&rest, 1).refuses());
        // a disk with shard volumes from before the marks says it too
        let old = dir.path().join("old");
        let shards = old.join(crate::s3d::store::shard::volume::SHARD_DIR);
        std::fs::create_dir_all(&shards).unwrap();
        std::fs::write(
            crate::s3d::store::shard::volume::volume_path(&shards, 1),
            b"x",
        )
        .unwrap();
        assert!(earlier_group(&[old], 1).why().contains("shard volumes"));
    }

    /// DURABLE27 round 2 (a K4 pattern): the group mark named no node, so a data disk moved from
    /// another server (with its mark) made this node refuse to form or join a new group for good.
    /// The mark names its node; another node's mark says nothing here, a mark from before is read
    /// for the node it names, and one that names none still refuses (the safe side).
    #[test]
    fn round2_a_disk_moved_from_another_node_does_not_stop_a_new_group() {
        let dir = tempfile::tempdir().unwrap();
        let moved = dir.path().join("azlin-data0");
        std::fs::create_dir_all(&moved).unwrap();
        mark_group(std::slice::from_ref(&moved), 5);
        assert!(earlier_group(std::slice::from_ref(&moved), 5).refuses());
        assert_eq!(
            earlier_group(std::slice::from_ref(&moved), 7),
            Earlier::Never,
            "node 5's disk stops node 7"
        );
        std::fs::write(
            moved.join(GROUP_MARK),
            "node 5 is in a metadata group since 1700000000\n",
        )
        .unwrap();
        assert_eq!(
            mark_owner("node 5 is in a metadata group since 1700000000\n"),
            Some(5)
        );
        assert_eq!(
            earlier_group(std::slice::from_ref(&moved), 7),
            Earlier::Never
        );
        assert!(earlier_group(std::slice::from_ref(&moved), 5).refuses());
        std::fs::write(moved.join(GROUP_MARK), "?").unwrap();
        assert!(
            earlier_group(std::slice::from_ref(&moved), 7).refuses(),
            "a mark that names no node refuses"
        );
    }

    /// X-DELTA-INTEGRITY3-12: a data disk the node cannot look at says nothing about its having been in a
    /// group. `earlier_group` read a failed stat of the group mark - and a shard directory that did not
    /// list - as "none here", so a node whose Raft log was lost, with every member pristine and one disk
    /// failing, formed a NEW group (`Initialize`) over its missing one: the writes of the new group
    /// vanish when the old log comes back (R01). Now the disks that cannot be looked at make the answer
    /// `Unknown`, which refuses like `Was`; a disk that says the node was in a group wins over one that
    /// cannot be looked at; and a node whose disks were all looked at and say nothing is still a new node.
    /// Entered through `earlier_group` and the decision the bootstrap loop makes of it. RED by `exists()`
    /// for `present()` (the mutant): a planted stat failure on the mark is `Never` and the group is
    /// formed.
    #[test]
    fn x_delta_integrity3_12_a_disk_that_cannot_be_looked_at_is_not_evidence_that_the_node_was_never_in_a_group(
    ) {
        use crate::util::present::fault;
        let dir = tempfile::tempdir().unwrap();
        let disk = |i: u32| dir.path().join(format!("azlin-data{i}"));
        for i in 0..2 {
            std::fs::create_dir_all(disk(i)).unwrap();
        }
        let both = [disk(0), disk(1)];
        // the control: every disk looked at, none says anything - a new node forms its group
        let earlier = earlier_group(&both, 1);
        assert_eq!(earlier, Earlier::Never);
        assert_eq!(
            bootstrap_decision(3, true, &[pristine(), pristine()], earlier.refuses()),
            Bootstrap::Initialize
        );
        // data1's group mark cannot be looked at (the stat fails): not "no mark" - the node refuses
        let planted = fault::plant(&disk(1).join(GROUP_MARK));
        let earlier = earlier_group(&both, 1);
        assert!(
            matches!(&earlier, Earlier::Unknown(why) if why.contains("azlin-data1")),
            "{earlier:?}"
        );
        assert_eq!(planted.fired(), 1);
        assert_eq!(
            bootstrap_decision(3, true, &[pristine(), pristine()], earlier.refuses()),
            Bootstrap::Refuse,
            "a node with a disk it cannot look at formed a new group"
        );
        // a disk that says it WAS in a group is the answer, whatever the other one does
        std::fs::write(disk(0).join(GROUP_MARK), r#"{"node": 1, "since": 5}"#).unwrap();
        assert!(matches!(earlier_group(&both, 1), Earlier::Was(_)));
        // a shard directory that does not list is the same unknown (ENOTDIR: a file where it should be)
        drop(planted);
        std::fs::remove_file(disk(0).join(GROUP_MARK)).unwrap();
        let shards = disk(1).join(crate::s3d::store::shard::volume::SHARD_DIR);
        std::fs::write(&shards, b"not a directory").unwrap();
        assert!(matches!(earlier_group(&both, 1), Earlier::Unknown(_)));
    }

    /// X-DELTA-INTEGRITY3-12: a disk whose group mark cannot be looked at is not written over - the mark
    /// may be there (this node's, or another's: a disk moved here). `exists()` read the failure as "no mark
    /// yet" and wrote one. RED by `exists()`: the mark is written.
    #[test]
    fn x_delta_integrity3_12_a_disk_whose_mark_cannot_be_looked_at_is_not_marked() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (
            dir.path().join("azlin-data0"),
            dir.path().join("azlin-data1"),
        );
        for d in [&a, &b] {
            std::fs::create_dir_all(d).unwrap();
        }
        let planted = crate::util::present::fault::plant(&b.join(GROUP_MARK));
        mark_group(&[a.clone(), b.clone()], 7);
        assert_eq!(planted.fired(), 1);
        assert!(
            a.join(GROUP_MARK).exists(),
            "the disk that could be looked at is marked"
        );
        assert!(
            !b.join(GROUP_MARK).exists(),
            "a disk whose mark could not be looked at was written over"
        );
    }

    #[test]
    fn a_fresh_node_in_a_running_block_waits_to_be_added_and_never_initializes() {
        // a replacement (or a node whose meta disk was wiped): the others run the block, so its
        // own `initialize` would write a second history at log id 0 and start an election
        assert_eq!(
            bootstrap_decision(3, true, &[running(7), running(7)], false),
            Bootstrap::Join
        );
        // one running peer is enough to know, even with the other one down
        assert_eq!(
            bootstrap_decision(3, true, &[running(7), None], false),
            Bootstrap::Join
        );
        // two fresh nodes next to one that runs (two replacements at once): never a new block,
        // whose leader would truncate the survivor's log back to index 0
        assert_eq!(
            bootstrap_decision(3, true, &[pristine(), running(3)], false),
            Bootstrap::Join
        );
        // a peer that initialized a moment ago (term 1, no leader yet) runs the block too
        let electing = Some(PeerRaft {
            term: 1,
            applied: 0,
            has_leader: false,
        });
        assert_eq!(
            bootstrap_decision(3, true, &[electing, pristine()], false),
            Bootstrap::Join
        );
        // a node that is not among the block's rows never initializes
        assert_eq!(
            bootstrap_decision(3, false, &[pristine(), pristine()], false),
            Bootstrap::Join
        );
    }

    /// REVIEW28-delta X-DELTA-NODE-DATA-10: a node whose core did not start (B5-4: the same entry
    /// fails on every replica) answered `/rpc/ping` with the empty term, applied index and leader
    /// of a core that is not there, and a newcomer read that as a peer that never had a log: with
    /// the others pristine too it formed a second group beside the real one (`Initialize`; the
    /// off-site copy then started a new group id). Before B5-4 those nodes exited and did not
    /// answer (`Wait`). The real producer (`RaftNode::ping`, over the wire) against the real
    /// consumer (`PeerRaft::of` into `bootstrap_decision`). (RED not run: on the old code `Ping`
    /// has no `core`, and the old reading of the same ping is `Initialize`.)
    #[tokio::test]
    async fn review28_delta_node_data_10_a_node_without_a_core_is_not_a_pristine_peer() {
        let dir = tempfile::tempdir().unwrap();
        let (node, _log, _sm) = started_without_a_core(dir.path(), |_| {}).await;
        assert!(!node.has_core());
        let sent = node.ping(2, "1.6.0".into(), false, false);
        let ping = azlin_proto::rpc::Ping::decode(&azlin_proto::rpc::encode(&sent)).unwrap();
        assert!(!ping.core, "a node without a core says so");
        assert_eq!(
            (ping.term, ping.applied, ping.leader),
            (0, 0, None),
            "what a missing core's state looks like: pristine"
        );
        assert_eq!(PeerRaft::of(&ping), None, "it said nothing of its Raft");
        // a newcomer next to such a peer (and another pristine one) waits; it forms nothing
        assert_eq!(
            bootstrap_decision(3, true, &[PeerRaft::of(&ping), pristine()], false),
            Bootstrap::Wait
        );
        // the old reading of the same answer: a pristine peer, so a second group
        let old = Some(PeerRaft {
            term: ping.term,
            applied: ping.applied,
            has_leader: ping.leader.is_some(),
        });
        assert_eq!(
            bootstrap_decision(3, true, &[old, pristine()], false),
            Bootstrap::Initialize,
            "why the field is read"
        );
        // and the operator can read why in /admin/status, not only in one event
        let said = node.explained("no raft leader".into());
        assert!(
            said.starts_with("no raft leader; this node's Raft core is not running: ")
                && said.len() > "no raft leader; this node's Raft core is not running: ".len(),
            "{said}"
        );
        node.shutdown().await;
    }

    /// REVIEW28 LANE-2-6 (the design question, decided: no reserve for deletes): a metadata disk
    /// with less than [`META_FREE_MIN`] free refuses EVERY entry before the log - a delete as a
    /// put, and the housekeeping that frees rows (a retention page, a purge page, `GcDone`) too -
    /// and takes them all at the margin. Through the function every proposal goes through, with
    /// the free space told by the test. (RED not run: it states the behaviour the register row
    /// asked to decide on, which is the one the code has; it fails if a kind of entry is let
    /// through, or if the margin moves.)
    #[tokio::test]
    async fn lane_2_6_a_full_metadata_disk_refuses_every_entry_and_the_margin_takes_them() {
        let dir = tempfile::tempdir().unwrap();
        let log = LogStore::open(&dir.path().join("raft.db")).unwrap();
        let sm =
            StateMachine::open(&dir.path().join("meta.db"), &dir.path().join("snapshots")).unwrap();
        let node = RaftNode::start(1, RaftNode::config(true), test_net(), log, sm.clone())
            .await
            .unwrap();
        node.initialize(BTreeMap::from([(1, BasicNode::new("127.0.0.1:1"))]))
            .await
            .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        while !node.is_leader().await {
            assert!(tokio::time::Instant::now() < deadline, "no leader");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let r = node.propose_to_log(put("k1", 10)).await;
        assert!(matches!(r, Ok(RaftResponse::Written { .. })), "{r:?}");
        let delete = |key: &str| RaftRequest::Delete {
            bucket: "b".into(),
            key: key.into(),
            at: 5,
            if_match: None,
        };
        let full = |_: &std::path::Path| Some(META_FREE_MIN - 1);
        let entries = [
            ("a put", put("k2", 10)),
            ("a delete", delete("k1")),
            (
                "a delete under its request id",
                RaftRequest::Proposed {
                    id: [7; 16],
                    from: 1,
                    at: 5,
                    inner: Box::new(delete("k1")),
                },
            ),
            (
                "a retention page",
                RaftRequest::RetentionPage {
                    at: 5,
                    uploads_before: 0,
                    cold_before: 0,
                    purge: Vec::new(),
                    limit: 10,
                },
            ),
            (
                "a purge page",
                RaftRequest::PurgeBucketPage {
                    bucket: "b".into(),
                    at: 5,
                    limit: 10,
                },
            ),
            (
                "the garbage collection's end",
                RaftRequest::GcDone { before: 1 },
            ),
        ];
        for (what, req) in entries {
            let r = node.propose_with_room(req, full).await;
            assert!(
                matches!(&r, Err(ProposeError::NotProposed(why)) if why.contains("the metadata disk is full")),
                "{what} was not refused on a full disk: {r:?}"
            );
            // X-DELTA-NODE-INIT-28: the leader's refusal says it is the whole group that takes no
            // writes (a follower's full disk costs the group nothing), not only this node
            assert!(
                matches!(&r, Err(ProposeError::NotProposed(why)) if why.contains("the whole group takes no new writes")),
                "{what}: the refusal does not say that the group is read-only: {r:?}"
            );
        }
        {
            let db = sm.lock();
            assert!(
                db.object("b", "k1", false).unwrap().is_some(),
                "a refused delete applied"
            );
            assert!(db.object("b", "k2", false).unwrap().is_none());
        }
        // exactly the margin: the delete is taken
        let at_margin = |_: &std::path::Path| Some(META_FREE_MIN);
        let r = node.propose_with_room(delete("k1"), at_margin).await;
        assert!(
            matches!(r, Ok(RaftResponse::Deleted { existed: true })),
            "{r:?}"
        );
        node.shutdown().await;
    }

    /// X-DELTA-NODE2-4: a pending release that raised the Raft protocol could be rolled back to the
    /// release before it - init's reboot into the old default after a crash loop, hung starts or the
    /// 50-minute deadline - and the group had written entries in the new format meanwhile (every
    /// member's word reached the entry's protocol within 15 s of the start, and the first client write
    /// after it was logged as `Proposed{..}`): the old release's `get_log_state` decodes the last entry
    /// of its own log at every start, fails on a variant it does not know and exits 1 for ever - on a
    /// one-node cluster the whole service, on the last node of three the node. Now a node whose release
    /// is pending tells its group it speaks only the base protocol, in the ping the group asks
    /// and in the gate's reading of the node itself, until init says it is promoted. Through the real
    /// producer (`RaftNode::ping`, over the wire encoding) and the real consumer (`speaks`/`gate_for`,
    /// what a leader asks before it seals an entry): the gate opens for a promoted node, closes
    /// while the node is pending - a one-node group included, where the pending node is the whole
    /// group - and opens again. Entries of the base protocol are never held. RED by the fix reverted
    /// (the compiled `PROTOCOL` in the ping and in the gate): the pending node says 7 and the gate stays open.
    #[tokio::test]
    async fn x_delta_node2_4_a_pending_node_tells_its_group_the_base_protocol_and_the_gate_stays_closed(
    ) {
        use azlin_proto::raft::{PROPOSED_PROTOCOL, PROTOCOL, PROTOCOL_BASE};
        // the peers' client is a reqwest client: it needs the process's crypto provider, which the
        // node's `main` installs and a test installs for itself
        crate::util::install_crypto_provider();
        let said = |n: &RaftNode| {
            let sent = n.ping(1, "1.6.0".into(), true, false);
            azlin_proto::rpc::Ping::decode(&azlin_proto::rpc::encode(&sent))
                .unwrap()
                .protocol
        };
        // a group of two: this node and a member that speaks the current protocol
        let dir = tempfile::tempdir().unwrap();
        let node = group_of(dir.path(), &[(1, "127.0.0.1:1"), (2, "127.0.0.1:2")]).await;
        node.set_asker(|id| (id == 2).then_some(PROTOCOL));
        node.ask_members().await;
        assert_eq!(said(&node), PROTOCOL);
        assert!(
            node.speaks(PROPOSED_PROTOCOL).await,
            "the gate of a promoted group"
        );
        // init says this release is pending its promotion
        node.set_upgrade_pending(true);
        assert_eq!(
            said(&node),
            PROTOCOL_BASE,
            "a pending node told its group it speaks the protocol it is built with"
        );
        assert!(
            !node.speaks(PROPOSED_PROTOCOL).await,
            "the gate opened for a group a pending node is in"
        );
        let why = node.gate_for(PROPOSED_PROTOCOL).await.unwrap_err();
        assert!(why.contains("not promoted yet"), "{why}");
        assert!(
            node.speaks(PROTOCOL_BASE).await,
            "base entries are never held"
        );
        // promoted: the gate opens, the ping says what the node is built with
        node.set_upgrade_pending(false);
        assert_eq!(said(&node), PROTOCOL);
        assert!(node.speaks(PROPOSED_PROTOCOL).await);
        node.shutdown().await;
        // the one-node group (stage 0): the pending node is the whole group
        let dir = tempfile::tempdir().unwrap();
        let alone = group_of(dir.path(), &[(1, "127.0.0.1:1")]).await;
        assert!(alone.speaks(PROPOSED_PROTOCOL).await);
        alone.set_upgrade_pending(true);
        assert!(
            !alone.speaks(PROPOSED_PROTOCOL).await,
            "a one-node cluster logged the new format under a release it can be rolled back from"
        );
        alone.set_upgrade_pending(false);
        assert!(alone.speaks(PROPOSED_PROTOCOL).await);
        alone.shutdown().await;
    }

    /// X-DELTA-NODE-DATA-10, the other side: a peer WITH a core that never had a log still reads
    /// as pristine, so a new block forms as before; and a ping from a release before the field
    /// reads as one with a core.
    #[tokio::test]
    async fn review28_delta_node_data_10_a_peer_with_a_core_reads_as_before() {
        let dir = tempfile::tempdir().unwrap();
        let node = group_of(dir.path(), &[(1, "127.0.0.1:1"), (2, "127.0.0.1:2")]).await;
        let sent = node.ping(1, "1.6.0".into(), true, false);
        assert!(sent.core && sent.ready && !sent.draining);
        assert_eq!(sent.protocol, azlin_proto::raft::PROTOCOL);
        assert!(
            PeerRaft::of(&sent).is_some(),
            "a core answers with its state"
        );
        assert_eq!(
            node.explained("no raft leader".into()),
            "no raft leader",
            "a node with a core adds nothing to its reason"
        );
        node.shutdown().await;
        let fresh = azlin_proto::rpc::Ping {
            core: true,
            ..Default::default()
        };
        assert_eq!(PeerRaft::of(&fresh), pristine());
        assert_eq!(
            bootstrap_decision(
                3,
                true,
                &[PeerRaft::of(&fresh), PeerRaft::of(&fresh)],
                false
            ),
            Bootstrap::Initialize,
            "every member answered with a core and none has a log: a new block"
        );
    }

    /// E11 (A2 of the audit of the owner's edge cases) through the real log: two writers read the
    /// same version and both put with the ETag of it, at once. Both proposals enter one Raft log (a
    /// group of three orders them the same way, by its leader), the apply transaction compares the
    /// ETag itself, and exactly one is Written; the other is PreconditionFailed - never both,
    /// never a silent overwrite. Which one wins is the log's order; the object and the bucket's
    /// usage hold the winner's bytes only.
    #[tokio::test]
    async fn two_concurrent_conditional_puts_enter_one_log_and_exactly_one_wins() {
        // the peers' client is a reqwest client: it needs the process's crypto provider, which the
        // node's `main` installs and a test installs for itself
        crate::util::install_crypto_provider();
        let dir = tempfile::tempdir().unwrap();
        let log = LogStore::open(&dir.path().join("raft.db")).unwrap();
        let sm =
            StateMachine::open(&dir.path().join("meta.db"), &dir.path().join("snapshots")).unwrap();
        let node = RaftNode::start(1, RaftNode::config(true), test_net(), log, sm.clone())
            .await
            .unwrap();
        node.initialize(BTreeMap::from([(1, BasicNode::new("127.0.0.1:1"))]))
            .await
            .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        while !node.is_leader().await {
            assert!(tokio::time::Instant::now() < deadline, "no leader");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // the version both writers read: etag "e"
        let seeded = node.propose_to_log(put("k", 10)).await;
        assert!(
            matches!(seeded, Ok(RaftResponse::Written { .. })),
            "{seeded:?}"
        );
        let swap = |etag: &str, size: u64| RaftRequest::Put {
            bucket: "b".into(),
            key: "k".into(),
            meta: azlin_proto::raft::ObjectMeta {
                size: azlin_proto::units::ByteSize::new(size),
                etag: etag.into(),
                ..Default::default()
            },
            if_match: Some("e".into()),
            if_none_match_any: false,
            quota: azlin_proto::raft::QuotaCheck::Enforce(azlin_proto::raft::StoredBytes(u64::MAX)),
        };
        let (a, b) = tokio::join!(
            node.propose_to_log(swap("ea", 11)),
            node.propose_to_log(swap("eb", 22))
        );
        let (a, b) = (a.unwrap(), b.unwrap());
        let (a_won, b_won) = (
            matches!(a, RaftResponse::Written { .. }),
            matches!(b, RaftResponse::Written { .. }),
        );
        assert!(a_won ^ b_won, "exactly one wins: {a:?} and {b:?}");
        let loser = if a_won { &b } else { &a };
        assert_eq!(
            *loser,
            RaftResponse::PreconditionFailed,
            "the other finds the winner's ETag"
        );
        let (etag, size) = if a_won { ("ea", 11) } else { ("eb", 22) };
        {
            let db = sm.lock();
            assert_eq!(
                db.object("b", "k", false)
                    .unwrap()
                    .map(|m| (m.etag, m.size.get())),
                Some((etag.to_string(), size)),
                "the winner's bytes only"
            );
            assert_eq!(
                db.usage("b").required("usage").unwrap(),
                (size, 1),
                "the bucket counts the winner's object once"
            );
        }
        node.shutdown().await;
    }
}

/// X-OFFSITE2-5: the cadence of the node's own snapshots is a knob; unset it is the constant it always
/// was (the default did not move), set it changes the cadence of the configuration the node starts
/// Raft with, and a value that does not read is refused whole (the default stands, with a sentence).
#[cfg(test)]
#[test]
fn x_offsite2_5_the_snapshot_cadence_is_a_knob_and_its_default_is_todays_constant() {
    let every = |c: &Config| match c.snapshot_policy {
        openraft::SnapshotPolicy::LogsSinceLast(n) => n,
        _ => 0,
    };
    // the default: 50,000 entries and a lag threshold of 100,000, as before the knob
    let today = RaftNode::config(false);
    assert_eq!(every(&today), 50_000);
    assert_eq!(today.replication_lag_threshold, 100_000);
    assert_eq!(snapshot_cadence(None), (50_000, None));
    // a value of the knob changes the cadence the node starts with, and the follower's lag threshold
    // follows it (never below what it was, never at or under the cadence)
    let (n, said) = snapshot_cadence(Some(" 20000 "));
    assert_eq!((n, said), (20_000, None));
    let tuned = RaftNode::config_with(false, n);
    assert_eq!(every(&tuned), 20_000);
    assert!(tuned.replication_lag_threshold > every(&tuned));
    let wide = RaftNode::config_with(false, 400_000);
    assert_eq!(wide.replication_lag_threshold, 800_000);
    for bound in [SNAPSHOT_ENTRIES_MIN, SNAPSHOT_ENTRIES_MAX] {
        assert!(
            RaftNode::config_with(true, bound).validate().is_ok(),
            "openraft takes a cadence of {bound}"
        );
    }
    // a value that does not read, or lies outside the bounds, is refused whole
    for bad in [
        "",
        "often",
        "12.5",
        "-3",
        "999",
        "1000001",
        "99999999999999999999",
    ] {
        let (n, said) = snapshot_cadence(Some(bad));
        assert_eq!(n, SNAPSHOT_ENTRIES, "{bad:?}: the default stands");
        let said = said.unwrap_or_default();
        assert!(
            said.contains(SNAPSHOT_ENTRIES_KEY) && said.contains("default of 50000"),
            "{bad:?}: {said}"
        );
    }
    assert_eq!(snapshot_cadence(Some("1000")).0, 1_000);
    assert_eq!(snapshot_cadence(Some("1000000")).0, 1_000_000);
}

#[cfg(test)]
mod members_test;

#[cfg(test)]
mod voters_tests;

#[cfg(test)]
#[path = "../review27/raft.rs"]
mod review27;
