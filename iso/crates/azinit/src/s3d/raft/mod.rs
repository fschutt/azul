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
use std::sync::Arc;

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

#[derive(Debug, thiserror::Error)]
pub enum ProposeError {
    /// Not the leader: forward there (`None` while an election is running).
    #[error("not the leader (leader: {0:?})")]
    NotLeader(Option<u64>),
    /// The leader refused it for now (the per-bucket delete throttle).
    #[error("throttled: {0}")]
    Throttled(String),
    /// Any other openraft error. The caller reports it as an internal error.
    #[error("raft: {0}")]
    Fatal(String),
}

/// This node's Raft instance.
pub struct RaftNode {
    /// The openraft handle. Most callers go through the methods below.
    pub raft: Raft<TypeConfig>,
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
        RaftRequest::Charged { inner, .. } => entry_chunks(inner),
        _ => 0,
    }
}

/// Whether `req` is small enough for one entry. A bigger request is refused before it reaches the
/// log.
pub fn entry_fits(req: &RaftRequest) -> bool {
    entry_chunks(req) <= MAX_CHUNKS_PER_ENTRY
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
pub fn bootstrap_decision(
    members: usize,
    me_in_members: bool,
    answers: &[Option<PeerRaft>],
) -> Bootstrap {
    if !me_in_members {
        return Bootstrap::Join;
    }
    if answers.iter().flatten().any(|p| !p.pristine()) {
        return Bootstrap::Join;
    }
    let answered = 1 + answers.iter().flatten().count();
    if answered >= members {
        Bootstrap::Initialize
    } else {
        Bootstrap::Wait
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
        let raft = Raft::new(id, config, net, log.clone(), sm.clone())
            .await
            .map_err(|e| e.to_string())?;
        Ok(Arc::new(RaftNode { raft }))
    }

    /// Whether this node has a vote or a log (openraft's `is_initialized`).
    pub async fn is_initialized(&self) -> Result<bool, String> {
        self.raft.is_initialized().await.map_err(|e| e.to_string())
    }

    /// Initializes a new block with these voters, or does nothing if this node is initialized
    /// already. Call it only when [`bootstrap_decision`] says [`Bootstrap::Initialize`].
    pub async fn initialize(&self, members: BTreeMap<u64, BasicNode>) -> Result<(), String> {
        match self.raft.is_initialized().await {
            Ok(true) => Ok(()),
            Ok(false) => match self.raft.initialize(members).await {
                Ok(()) => Ok(()),
                Err(RaftError::APIError(openraft::error::InitializeError::NotAllowed(_))) => Ok(()),
                Err(e) => Err(e.to_string()),
            },
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn metrics(&self) -> Metrics {
        self.raft.metrics().borrow().clone()
    }

    pub async fn leader(&self) -> Option<u64> {
        self.raft.current_leader().await
    }

    #[allow(deprecated)]
    pub async fn is_leader(&self) -> bool {
        self.raft.is_leader().await.is_ok()
    }

    /// Proposes at this node (must be the leader) and waits for the apply result.
    pub async fn propose(&self, req: RaftRequest) -> Result<RaftResponse, ProposeError> {
        match self.raft.client_write(req).await {
            Ok(r) => Ok(r.data),
            Err(RaftError::APIError(ClientWriteError::ForwardToLeader(f))) => {
                Err(ProposeError::NotLeader(f.leader_id))
            }
            Err(RaftError::APIError(e)) => Err(ProposeError::Fatal(e.to_string())),
            Err(RaftError::Fatal(e)) => Err(ProposeError::Fatal(e.to_string())),
        }
    }

    /// A read-index check at the leader (openraft's `ensure_linearizable`). A read after it sees
    /// every write committed before it.
    pub async fn ensure_linearizable(&self) -> Result<(), ProposeError> {
        match self.raft.ensure_linearizable().await {
            Ok(_) => Ok(()),
            Err(RaftError::APIError(CheckIsLeaderError::ForwardToLeader(f))) => {
                Err(ProposeError::NotLeader(f.leader_id))
            }
            Err(RaftError::APIError(CheckIsLeaderError::QuorumNotEnough(_))) => {
                Err(ProposeError::NotLeader(None))
            }
            Err(RaftError::Fatal(e)) => Err(ProposeError::Fatal(e.to_string())),
        }
    }

    /// Replaces the membership: the new node set becomes the voters. Used when a dead server is
    /// replaced. The new nodes are added as learners first, so they catch up before they vote.
    pub async fn change_membership(&self, members: BTreeMap<u64, BasicNode>) -> Result<(), String> {
        use openraft::ChangeMembers;
        let ids: std::collections::BTreeSet<u64> = members.keys().copied().collect();
        self.raft
            .change_membership(ChangeMembers::AddNodes(members.clone()), false)
            .await
            .map_err(|e| e.to_string())?;
        self.raft
            .change_membership(ChangeMembers::ReplaceAllVoters(ids), false)
            .await
            .map_err(|e| e.to_string())?;
        self.raft
            .change_membership(ChangeMembers::ReplaceAllNodes(members), false)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Forces a snapshot now (`/admin/snapshot`; the chaos "snapshot + log truncation" scenarios).
    pub async fn trigger_snapshot(&self) -> Result<(), String> {
        self.raft
            .trigger()
            .snapshot()
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn shutdown(&self) {
        let _ = self.raft.shutdown().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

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
                size: 1,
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
        let r = node.propose(put("k1", 10)).await;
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
        let r = node.propose(put("k2", 256 << 10)).await;
        assert!(!matches!(r, Ok(RaftResponse::Written { .. })), "{r:?}");
        // space is freed
        sm.lock()
            .conn
            .execute_batch("pragma max_page_count = 1073741823")
            .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        loop {
            match node.propose(put("k3", 10)).await {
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
        let db = sm.lock();
        assert!(
            db.object("b", "k2", false).unwrap().is_some(),
            "the entry the full disk held up applied: never skipped"
        );
        assert!(db.object("b", "k3", false).unwrap().is_some());
        drop(db);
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
            bootstrap_decision(3, true, &[pristine(), pristine()]),
            Bootstrap::Initialize
        );
        // one peer still boots: the block waits for it (it might run the block already)
        assert_eq!(
            bootstrap_decision(3, true, &[pristine(), None]),
            Bootstrap::Wait
        );
        // alone it waits: a single node of three never forms a block
        assert_eq!(bootstrap_decision(3, true, &[None, None]), Bootstrap::Wait);
        // a one-node block (1+0) forms at once
        assert_eq!(bootstrap_decision(1, true, &[]), Bootstrap::Initialize);
        // nor with two of four
        assert_eq!(
            bootstrap_decision(4, true, &[pristine(), None, None]),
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
            bootstrap_decision(3, true, &[None, pristine()]),
            Bootstrap::Wait
        );
        assert_eq!(
            bootstrap_decision(5, true, &[pristine(), pristine(), pristine(), None]),
            Bootstrap::Wait
        );
        // every member answered without a log: a new block
        assert_eq!(
            bootstrap_decision(3, true, &[pristine(), pristine()]),
            Bootstrap::Initialize
        );
    }

    #[test]
    fn a_fresh_node_in_a_running_block_waits_to_be_added_and_never_initializes() {
        // a replacement (or a node whose meta disk was wiped): the others run the block, so its
        // own `initialize` would write a second history at log id 0 and start an election
        assert_eq!(
            bootstrap_decision(3, true, &[running(7), running(7)]),
            Bootstrap::Join
        );
        // one running peer is enough to know, even with the other one down
        assert_eq!(
            bootstrap_decision(3, true, &[running(7), None]),
            Bootstrap::Join
        );
        // two fresh nodes next to one that runs (two replacements at once): never a new block,
        // whose leader would truncate the survivor's log back to index 0
        assert_eq!(
            bootstrap_decision(3, true, &[pristine(), running(3)]),
            Bootstrap::Join
        );
        // a peer that initialized a moment ago (term 1, no leader yet) runs the block too
        let electing = Some(PeerRaft {
            term: 1,
            applied: 0,
            has_leader: false,
        });
        assert_eq!(
            bootstrap_decision(3, true, &[electing, pristine()]),
            Bootstrap::Join
        );
        // a node that is not among the block's rows never initializes
        assert_eq!(
            bootstrap_decision(3, false, &[pristine(), pristine()]),
            Bootstrap::Join
        );
    }
}
