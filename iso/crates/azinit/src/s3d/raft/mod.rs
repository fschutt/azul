//! openraft glue (§4.4, D7): one Raft group per block; the log carries `RaftRequest`s; the state machine
//! is `meta.db`. Followers forward writes and linearizable reads to the leader (the `cluster` module).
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
    /// The leader refused it for now (the per-bucket delete throttle, D42).
    #[error("throttled: {0}")]
    Throttled(String),
    #[error("raft: {0}")]
    Fatal(String),
}

pub struct RaftNode {
    pub raft: Raft<TypeConfig>,
}

/// The most chunk refs one entry may carry (RC15): 8 GiB of object at 4 MiB a chunk, about 1 MB
/// encoded; with [`RaftNode::config`]'s 64 entries an append stays within the cluster body cap.
pub const MAX_CHUNKS_PER_ENTRY: usize = 2048;

/// The chunk refs an entry carries.
pub fn entry_chunks(req: &RaftRequest) -> usize {
    match req {
        RaftRequest::Put { meta, .. } => meta.chunks.len(),
        RaftRequest::PartPut { part, .. } => part.chunks.len(),
        _ => 0,
    }
}

pub fn entry_fits(req: &RaftRequest) -> bool {
    entry_chunks(req) <= MAX_CHUNKS_PER_ENTRY
}

/// What a node whose Raft log is empty does at start (RC3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bootstrap {
    /// Every peer that answered has no log either and a majority of the block answered: this is a
    /// new block, form it (every founding node writes the same membership at log id 0).
    Initialize,
    /// A peer already runs the block: wait until its leader adds this node (`membership_loop`).
    /// Initializing here would write a second history at log id 0 and start an election.
    Join,
    /// Too few answers to tell.
    Wait,
}

/// A peer's Raft state from `/rpc/ping`, for [`bootstrap_decision`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerRaft {
    pub term: u64,
    pub applied: u64,
    pub has_leader: bool,
}

impl PeerRaft {
    /// No vote, no log, no leader: a node that never was in a running block.
    pub fn pristine(&self) -> bool {
        self.term == 0 && self.applied == 0 && !self.has_leader
    }
}

/// `members`: the block's node rows (this node among them when `me_in_members`); `answers`: one
/// entry per other member, `None` when it did not answer. This node itself has an empty log.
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
    if answered.saturating_mul(2) > members {
        Bootstrap::Initialize
    } else {
        Bootstrap::Wait
    }
}

impl RaftNode {
    /// Election timeout 1.5-3 s, heartbeat 500 ms (§4.4). Tests may shorten them.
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
            // RC15: 64 entries of at most MAX_CHUNKS_PER_ENTRY refs per append
            max_payload_entries: 64,
            // RC16: a snapshot every 50k entries (each copies meta.db); followers further behind
            // than 100k entries get the snapshot, nearer ones the log
            snapshot_policy: openraft::SnapshotPolicy::LogsSinceLast(50_000),
            replication_lag_threshold: 100_000,
            max_in_snapshot_log_to_keep: 1000,
            purge_batch_size: 256,
            ..Default::default()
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

    /// Initializes a fresh cluster with these voters (no-op if already initialized). Only after
    /// [`bootstrap_decision`] said so (RC3).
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

    /// A read-index check at the leader (`ensure_linearizable`, §4.3).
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

    /// Replaces the membership: the new node set becomes the voters (§7.4 "replacing a dead server").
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

    #[test]
    fn raft_messages_stay_small_enough_for_a_768_mb_node() {
        // RC15: at most 64 entries per append, each of at most 2048 chunk refs (8 GiB of object)
        let c = RaftNode::config(false);
        assert!(c.max_payload_entries <= 64);
        assert_eq!(MAX_CHUNKS_PER_ENTRY, 2048);
        let chunk = azlin_proto::raft::ChunkRef {
            id: [0; 16],
            len: 1,
            piece_len: 1,
            rot: 0,
            pieces: vec![],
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
            quota_bytes: 0,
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
    fn a_fresh_node_forms_a_new_block_only_with_a_pristine_majority() {
        // a new 2+1 block: both peers answer and have no log yet
        assert_eq!(
            bootstrap_decision(3, true, &[pristine(), pristine()]),
            Bootstrap::Initialize
        );
        // one peer still boots: two of three is a majority
        assert_eq!(
            bootstrap_decision(3, true, &[pristine(), None]),
            Bootstrap::Initialize
        );
        // alone it waits: a single node of three never forms a block
        assert_eq!(bootstrap_decision(3, true, &[None, None]), Bootstrap::Wait);
        // a one-node block (1+0) forms at once
        assert_eq!(bootstrap_decision(1, true, &[]), Bootstrap::Initialize);
        // two of four is no majority
        assert_eq!(
            bootstrap_decision(4, true, &[pristine(), None, None]),
            Bootstrap::Wait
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
