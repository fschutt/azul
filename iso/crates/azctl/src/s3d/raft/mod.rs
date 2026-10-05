//! openraft glue (§4.4, D7): one Raft group per block; the log carries `RaftRequest`s; the state machine
//! is `meta.db`. Followers forward writes and linearizable reads to the leader (the `cluster` module).

pub mod network;

use std::collections::BTreeMap;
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

#[derive(Debug, thiserror::Error)]
pub enum ProposeError {
    /// Not the leader: forward there (`None` while an election is running).
    #[error("not the leader (leader: {0:?})")]
    NotLeader(Option<u64>),
    #[error("raft: {0}")]
    Fatal(String),
}

pub struct RaftNode {
    pub id: u64,
    pub raft: Raft<TypeConfig>,
    pub sm: StateMachine,
    pub log: LogStore,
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
            max_payload_entries: 300,
            snapshot_policy: openraft::SnapshotPolicy::LogsSinceLast(5000),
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
        Ok(Arc::new(RaftNode { id, raft, sm, log }))
    }

    /// Initializes a fresh cluster with these voters (no-op if already initialized).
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

    /// Waits until this node knows a leader and has applied at least up to its last log, or times out.
    pub async fn wait_ready(&self, timeout: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let m = self.metrics();
            let caught_up = match (m.last_log_index, m.last_applied.as_ref()) {
                (Some(l), Some(a)) => a.index >= l,
                (None, _) => true,
                _ => false,
            };
            if m.current_leader.is_some() && caught_up {
                return true;
            }
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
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
