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

pub mod network;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::raft::{RaftRequest, RaftResponse};
use openraft::error::{CheckIsLeaderError, ClientWriteError, RaftError};
use openraft::{BasicNode, Config, Raft, RaftMetrics};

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
#[derive(Debug, thiserror::Error)]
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

/// This node's Raft instance.
pub struct RaftNode {
    /// The openraft handle ([`RaftNode::handle`]). A core that a storage failure stopped is
    /// started anew in its place ([`keep_running`]).
    raft: std::sync::RwLock<Raft<TypeConfig>>,
    /// What a new core starts from: the same log and state machine.
    id: u64,
    config: Arc<Config>,
    net: network::Factory,
    log: LogStore,
    sm: StateMachine,
    /// Set by [`RaftNode::shutdown`]: a core that stops then stays stopped.
    stopping: AtomicBool,
    /// Whether the full metadata disk was said already (once per spell, as an event).
    full_told: AtomicBool,
    /// The Raft protocol each member of the group last said it speaks (its ping; none while it
    /// never answered), and when it was last asked ([`RaftNode::gate`]).
    spoke: std::sync::Mutex<BTreeMap<u64, (Option<u32>, tokio::time::Instant)>>,
    /// Until when this node grants no vote ([`RaftNode::vote`]): it started without a vote in
    /// its log (a new node, or one that lost both log copies), so it may have voted in a term
    /// already (R37).
    no_votes_until: Option<tokio::time::Instant>,
}

/// How long a proposal waits for its entry to commit and apply: a leader cut off from its
/// majority answers 503 after this instead of holding the request for the whole partition
/// (R23).
const PROPOSE_WAIT: Duration = Duration::from_secs(10);

/// How often a member is asked for its Raft protocol at most ([`RaftNode::gate`]).
const SPOKE_FOR: Duration = Duration::from_secs(60);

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
const META_FREE_MIN: u64 = 8 << 20;

/// The free bytes of the filesystem `dir` is on; none where that cannot be told.
fn free_bytes(dir: &std::path::Path) -> Option<u64> {
    #[cfg(unix)]
    {
        let st = rustix::fs::statvfs(dir).ok()?;
        Some(st.f_bavail.saturating_mul(st.f_frsize))
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        None
    }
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
        | RaftRequest::Proposed { inner, .. } => entry_chunks(inner),
        _ => 0,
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

/// What says node `me` was in a metadata group before, when its Raft log is empty: a data disk
/// with its group mark, or one with shard volumes (only a running group writes shards). None for
/// a node that never was. A disk whose mark names another node was moved here from it: that
/// node's group and shards say nothing about this one (DURABLE27 round 2: such a disk refused a
/// new group for good).
pub fn earlier_group(data_dirs: &[std::path::PathBuf], me: u64) -> Option<String> {
    for d in data_dirs {
        let mark = d.join(GROUP_MARK);
        if mark.exists() {
            let owner = crate::util::safe_fs::read_regular_string(&mark, 4096)
                .ok()
                .and_then(|t| mark_owner(&t));
            match owner {
                Some(n) if n != me => {
                    log::warn!(target: "azlin::bootstrap", "{} carries the group mark of node {n}, not of this node {me}: a disk moved here; it says nothing about this node's group", d.display());
                    continue;
                }
                _ => return Some(format!("{} carries {GROUP_MARK}", d.display())),
            }
        }
        let shards = d.join(crate::s3d::store::shard::volume::SHARD_DIR);
        if crate::s3d::store::shard::volume::volume_numbers(&shards).is_ok_and(|v| !v.is_empty()) {
            return Some(format!("{} holds shard volumes", shards.display()));
        }
    }
    None
}

/// Marks every data disk as one of a node in a metadata group ([`GROUP_MARK`]). A disk that
/// cannot take the mark is logged; the others still carry it.
pub fn mark_group(data_dirs: &[std::path::PathBuf], node: u64) {
    for d in data_dirs {
        let p = d.join(GROUP_MARK);
        if p.exists() {
            continue;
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
/// `earlier` is [`earlier_group`]: a node that was in a group never forms a new one.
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

impl RaftNode {
    /// Election timeout 1.5-3 s, heartbeat 500 ms. Tests may shorten them.
    pub fn config(fast: bool) -> Config {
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
            install_snapshot_timeout: 60_000,
            // At most 64 entries of at most MAX_CHUNKS_PER_ENTRY refs per append, so an append
            // fits the cluster's body cap.
            max_payload_entries: 64,
            // A snapshot every 50k entries, since each one copies meta.db. A follower more than
            // 100k entries behind gets the snapshot, a nearer one the log.
            snapshot_policy: openraft::SnapshotPolicy::LogsSinceLast(50_000),
            replication_lag_threshold: 100_000,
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

    pub async fn start(
        id: u64,
        config: Config,
        net: network::Factory,
        log: LogStore,
        sm: StateMachine,
    ) -> Result<Arc<RaftNode>, String> {
        let config = Arc::new(config.validate().map_err(|e| e.to_string())?);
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
        let raft = Raft::new(id, config.clone(), net.clone(), log.clone(), sm.clone())
            .await
            .map_err(|e| e.to_string())?;
        let node = Arc::new(RaftNode {
            raft: std::sync::RwLock::new(raft),
            id,
            config,
            net,
            log,
            sm,
            stopping: AtomicBool::new(false),
            full_told: AtomicBool::new(false),
            spoke: Default::default(),
            no_votes_until,
        });
        tokio::spawn(keep_running(Arc::downgrade(&node), first));
        Ok(node)
    }

    /// The running core's openraft handle (the Raft RPCs go straight to it).
    pub fn handle(&self) -> Raft<TypeConfig> {
        self.raft.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Starts a new core in place of one that stopped, as a restart of the node would: the old
    /// one is shut down, its state machine fenced (a batch its worker still had queued never
    /// applies after the new core read where meta.db stands), the log's copies opened again (a
    /// copy a full or failing disk left out comes back when it can), then a core over the same
    /// log and meta.db, which goes on from `applied`.
    async fn restart(&self) -> Result<(), String> {
        let old = self.handle();
        let _ = old.shutdown().await;
        let sm = self.sm.fenced().await;
        if let Err(e) = self.log.reopen() {
            log::warn!(target: "azlin::raft", "the Raft log's copies did not open again ({e}); the core starts on them as they are");
        }
        let raft = Raft::new(
            self.id,
            self.config.clone(),
            self.net.clone(),
            self.log.clone(),
            sm,
        )
        .await
        .map_err(|e| e.to_string())?;
        *self.raft.write().unwrap_or_else(|p| p.into_inner()) = raft;
        Ok(())
    }

    /// Whether this node has a vote or a log (openraft's `is_initialized`).
    pub async fn is_initialized(&self) -> Result<bool, String> {
        self.handle()
            .is_initialized()
            .await
            .map_err(|e| e.to_string())
    }

    /// Initializes a new block with these voters, or does nothing if this node is initialized
    /// already. Call it only when [`bootstrap_decision`] says [`Bootstrap::Initialize`].
    pub async fn initialize(&self, members: BTreeMap<u64, BasicNode>) -> Result<(), String> {
        let raft = self.handle();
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
        self.handle().metrics().borrow().clone()
    }

    pub async fn leader(&self) -> Option<u64> {
        self.handle().current_leader().await
    }

    /// The nodes of this metadata group as this node's membership has them: voters and
    /// learners, each of which applies the log.
    pub fn members(&self) -> std::collections::BTreeSet<u64> {
        self.metrics()
            .membership_config
            .nodes()
            .map(|(id, _)| *id)
            .collect()
    }

    #[allow(deprecated)]
    pub async fn is_leader(&self) -> bool {
        self.handle().is_leader().await.is_ok()
    }

    /// Proposes at this node (must be the leader) and waits for the apply result. An entry that
    /// needs a newer Raft protocol than every member speaks is refused for now ([`Self::gate`]).
    #[allow(clippy::result_large_err)] // openraft's error types, as they come
    pub async fn propose_to_log(&self, req: RaftRequest) -> Result<RaftResponse, ProposeError> {
        if let Some(free) = self
            .sm
            .db_path
            .parent()
            .and_then(free_bytes)
            .filter(|f| *f < META_FREE_MIN)
        {
            let why = format!(
                "the metadata disk is full ({free} bytes free at {}): nothing new is logged until there is room",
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
        let raft = self.handle();
        let written = tokio::time::timeout(PROPOSE_WAIT, raft.client_write(req))
            .await
            .ok();
        write_outcome(written.map(|w| w.map(|r| r.data)))
    }

    /// OD20, M48: an entry that needs a newer Raft protocol than the base one is logged only
    /// once every node of the group (voters and learners: each one applies it) says it speaks
    /// it, asked by ping at most once a minute. Until then the write is refused for now (503
    /// SlowDown); it never reaches a log a member could not read. Entries of the base protocol
    /// (every one today) pass without asking.
    async fn gate(&self, req: &RaftRequest) -> Result<(), String> {
        self.gate_for(req.protocol()).await
    }

    /// Whether every node of the group speaks protocol `need` ([`Self::gate`]): a leader picks
    /// the entries it logs by it (RF4: a request id, paged purges, from protocol 6 on).
    pub async fn speaks(&self, need: u32) -> bool {
        self.gate_for(need).await.is_ok()
    }

    async fn gate_for(&self, need: u32) -> Result<(), String> {
        if need <= azlin_proto::raft::PROTOCOL_BASE {
            return Ok(());
        }
        let members: Vec<u64> = self
            .metrics()
            .membership_config
            .nodes()
            .map(|(id, _)| *id)
            .collect();
        // a member is asked at most once a minute, answering or not (every write asks, RF4:
        // a member that is down must not cost each one a ping); its last word counts until it
        // says otherwise, as no node goes back below a release that raised the protocol (the
        // release floor, C06)
        for id in members.iter().copied().filter(|id| *id != self.id) {
            let asked = self
                .spoke
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(&id)
                .is_some_and(|(_, at)| at.elapsed() < SPOKE_FOR);
            if asked {
                continue;
            }
            let said = self.net.client.ping(id).await.ok().map(|p| p.protocol);
            let mut spoke = self.spoke.lock().unwrap_or_else(|p| p.into_inner());
            let before = spoke.get(&id).and_then(|(p, _)| *p);
            spoke.insert(id, (said.or(before), tokio::time::Instant::now()));
        }
        let spoke = self.spoke.lock().unwrap_or_else(|p| p.into_inner()).clone();
        azlin_proto::raft::protocol_gate(need, members, |id| {
            if id == self.id {
                return Some(azlin_proto::raft::PROTOCOL);
            }
            spoke.get(&id).and_then(|(p, _)| *p)
        })
    }

    /// A read-index check at the leader (openraft's `ensure_linearizable`). A read after it sees
    /// every write committed before it.
    pub async fn ensure_linearizable(&self) -> Result<(), ProposeError> {
        match self.handle().ensure_linearizable().await {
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

    /// Replaces the membership: the new node set becomes the voters. Used when a dead server is
    /// replaced. The new nodes are added as learners first, so they catch up before they vote.
    pub async fn change_membership(&self, members: BTreeMap<u64, BasicNode>) -> Result<(), String> {
        use openraft::ChangeMembers;
        let ids: std::collections::BTreeSet<u64> = members.keys().copied().collect();
        let raft = self.handle();
        raft.change_membership(ChangeMembers::AddNodes(members.clone()), false)
            .await
            .map_err(|e| e.to_string())?;
        raft.change_membership(ChangeMembers::ReplaceAllVoters(ids), false)
            .await
            .map_err(|e| e.to_string())?;
        raft.change_membership(ChangeMembers::ReplaceAllNodes(members), false)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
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
        self.handle().vote(req).await.map_err(Box::new)
    }

    /// Forces a snapshot now (`/admin/snapshot`; the chaos "snapshot + log truncation" scenarios).
    pub async fn trigger_snapshot(&self) -> Result<(), String> {
        self.handle()
            .trigger()
            .snapshot()
            .await
            .map_err(|e| e.to_string())
    }

    /// Shuts the core down for good (the node stops): no new core starts after it.
    pub async fn shutdown(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        let _ = self.handle().shutdown().await;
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
        let mut rx = n.handle().metrics();
        drop(n);
        let started = tokio::time::Instant::now();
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
        let Some(n) = node.upgrade() else {
            return;
        };
        if n.stopping.load(Ordering::SeqCst) || matches!(stopped, openraft::error::Fatal::Stopped) {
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
mod tests {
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

    fn test_net() -> network::Factory {
        let control = crate::s3d::control::Control::new(
            1,
            None,
            None,
            azlin_proto::keys::BoxKey::generate(),
            Duration::from_secs(10),
            86_400,
        );
        network::Factory {
            client: Arc::new(crate::s3d::cluster::Client::new(Arc::new(control), None).unwrap()),
        }
    }

    fn put(key: &str, meta_bytes: usize) -> RaftRequest {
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
        let r = node.propose_to_log(put("k2", 256 << 10)).await;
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
        assert_eq!(earlier_group(&disks, 1), None, "a new node");
        mark_group(&disks, 1);
        // data0 (with the log) is gone: the others still say it
        let rest = disks.get(1..).unwrap().to_vec();
        assert!(earlier_group(&rest, 1).is_some());
        // a disk with shard volumes from before the marks says it too
        let old = dir.path().join("old");
        let shards = old.join(crate::s3d::store::shard::volume::SHARD_DIR);
        std::fs::create_dir_all(&shards).unwrap();
        std::fs::write(
            crate::s3d::store::shard::volume::volume_path(&shards, 1),
            b"x",
        )
        .unwrap();
        assert!(earlier_group(&[old], 1).unwrap().contains("shard volumes"));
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
        assert!(earlier_group(std::slice::from_ref(&moved), 5).is_some());
        assert_eq!(
            earlier_group(std::slice::from_ref(&moved), 7),
            None,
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
        assert_eq!(earlier_group(std::slice::from_ref(&moved), 7), None);
        assert!(earlier_group(std::slice::from_ref(&moved), 5).is_some());
        std::fs::write(moved.join(GROUP_MARK), "?").unwrap();
        assert!(
            earlier_group(std::slice::from_ref(&moved), 7).is_some(),
            "a mark that names no node refuses"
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
}

#[cfg(test)]
#[path = "../review27/raft.rs"]
mod review27;
